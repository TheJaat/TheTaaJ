//! usb - the USB bus driver: an xHCI host controller, its hubs, and
//! what is plugged into them, handed to their class drivers (K78).
//!
//! What the driver does with the controller is in the `usb` crate,
//! tested there against a simulated controller and devices; this program
//! gives it the controller's real registers, its real DMA memory and a
//! way to wait. It enumerates every device - behind hubs too (K2) - and
//! keeps none of their classes' work: each is handed over (`usb::class`)
//! on a channel to the program for its class,
//!
//!   - keyboards and mice (boot protocol) to `usbhid`, with every report
//!     their interrupt endpoints send - asked for again here;
//!   - speakers (USB Audio Class 1, K240) to `usbaudio`, set up, with
//!     a sound buffer of DMA memory of their own: it asks for batches
//!     of isochronous packets from it, checked and queued here, each
//!     answered once its last packet has gone;
//!   - sticks (SCSI over the Bulk-Only Transport) to `usbstorage`,
//!     configured, with a buffer of DMA memory of their own: the bulk
//!     transfers and the two control requests the class needs are asked
//!     of this program, checked against what was handed out, and done.
//!
//! So a bug in a class driver costs it a restart, not the bus and every
//! other device on it: when `usbstorage` stopped answering (`disk
//! stall`), before K78 init restarted this whole program and the
//! keyboard went with the stick.
//!
//! Devices may come and go: a port change is an event, and a device
//! plugged in later is enumerated then; one pulled out loses its slot,
//! and its class driver hears so.
//!
//! Startup handles, from init:
//!   0  the controller's registers: the memory of its BAR 0, uncached
//!   1  its DMA memory: physically contiguous, its address known
//!   2  the device channel: the PciDeviceInfo comes first, then the
//!      sticks' buffer's physical address, then the sound buffer's
//!      (K240), with the buffers
//!   3  the channel to usbhid (send and receive)
//!   4  the channel to usbstorage (send and receive)
//!   5  pings from init (abi::PING)
//!   6  the channel to usbaudio (send and receive; K240)
//!
//! The controller's interrupt (MSI or MSI-X) is claimed here (K75); a
//! controller without one is polled.

#![no_std]
#![no_main]

use abi::PciDeviceInfo;
use taaj::{println, Error, Handle};
use usb::audio;
use usb::class::{self, Message, Place, Sound, What, MESSAGE_MAX};
use usb::descriptor;
use usb::device::{self, Attached, Kind};
use usb::storage::{self, Pipes};
use usb::xhci::{self, layout, Bus, Controller, Dma, Event, Failure};

taaj::program!(main);

/// The controller's registers, mapped here, and its interrupt.
struct Registers {
    base: *mut u8,
    size: usize,
    interrupt: Option<Handle>,
}

impl Bus for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is).
        // Volatile: each read is a question to the controller.
        // Little-endian, as every xHCI register is (TheTaaJ K163).
        u32::from_le(unsafe { self.base.add(register).cast::<u32>().read_volatile() })
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: as for `read`.
        unsafe { self.base.add(register).cast::<u32>().write_volatile(value.to_le()) }
    }

    /// With an interrupt: until it fires, or the next tick. The kernel
    /// counts interrupts, so one that fired before the wait is not lost.
    /// Polled: give the CPU away.
    fn pause(&mut self) {
        match self.interrupt {
            Some(line) => {
                if let Ok(Some(_)) = taaj::object_wait_until(&[line], taaj::ticks() + 1) {
                    let _ = taaj::interrupt_wait(line); // pending: returns at once
                }
            }
            None => taaj::yield_now(),
        }
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }

    fn size(&self) -> usize {
        self.size
    }
}

/// A batch of a speaker's packets queued (K240): its request, its last
/// TRB (which its event names), its bytes.
#[derive(Clone, Copy)]
struct Batch {
    seq: u32,
    last: u64,
    packets: u8,
    bytes: u32,
}

/// The most batches queued on a speaker at once.
const BATCHES: usize = 16;

/// A device in use.
struct InUse {
    attached: Attached,
    /// A speaker's batches queued (K240): oldest first, with no gaps -
    /// a new one goes in the first free place.
    batches: [Option<Batch>; BATCHES],
    /// Failed transfers in a row: a device that only fails is let go.
    errors: u32,
}

/// A class driver's channel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassOf {
    Hid,
    Storage,
    Audio,
}

/// The buffer handed to usbstorage for its sticks' commands: DMA memory
/// of the controller's (the IOMMU lets the controller reach it, K27), of
/// `storage::BUFFER` bytes at least - init's, given with the controller.
struct Buffer {
    memory: Handle,
    physical: u64,
}

struct Driver {
    controller: Controller<Registers>,
    devices: [Option<InUse>; xhci::SLOTS as usize],
    hid: Handle,
    storage: Handle,
    audio: Option<Handle>,
    buffer: Option<Buffer>,
    /// The speakers' sound buffer (K240), `audio::BUFFER` bytes.
    sound: Option<Buffer>,
    /// Ports whose device was looked at and is not driven (a hub, a
    /// pointer without the boot protocol, ...), one bit each: left
    /// alone until it is unplugged. Enumerating a device resets its
    /// port, and the reset raises another port event; without this,
    /// each such device was enumerated again on every event (seen
    /// in VMware: three times each).
    not_driven: [u64; 4],
}

impl Driver {
    fn is_not_driven(&self, port: u8) -> bool {
        self.not_driven[usize::from(port / 64)] & (1 << (port % 64)) != 0
    }

    fn set_not_driven(&mut self, port: u8, not_driven: bool) {
        let (word, bit) = (usize::from(port / 64), 1u64 << (port % 64));
        if not_driven {
            self.not_driven[word] |= bit;
        } else {
            self.not_driven[word] &= !bit;
        }
    }

    fn channel(&self, class: ClassOf) -> Handle {
        match class {
            ClassOf::Hid => self.hid,
            ClassOf::Storage => self.storage,
            ClassOf::Audio => self.audio.unwrap_or(0),
        }
    }

    /// Tells a class driver; one that is not running (yet, or any more)
    /// hears it all again when it says Hello.
    fn tell(&self, class: ClassOf, message: Message, handles: &[Handle]) {
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        if taaj::send(self.channel(class), &out[..n], handles).is_err() {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }

    /// What a class driver is handed of a device: one message per
    /// keyboard or mouse in it, or its stick.
    fn hand_over(&self, attached: &Attached, class: ClassOf) {
        let device = |what| class::Device {
            slot: attached.slot,
            port: attached.port,
            route: attached.route,
            speed: attached.speed.id(),
            vendor: attached.vendor,
            product: attached.product,
            what,
        };
        match class {
            ClassOf::Hid => {
                for function in attached.functions.iter().flatten() {
                    let what = match function.kind {
                        Kind::Keyboard => What::Keyboard { dci: function.dci, packet: function.packet },
                        Kind::Mouse => What::Mouse { dci: function.dci, packet: function.packet },
                    };
                    self.tell(ClassOf::Hid, Message::Attached(device(what)), &[]);
                }
            }
            ClassOf::Storage => {
                if let Some(pipes) = attached.storage {
                    self.tell(ClassOf::Storage, Message::Attached(device(What::Stick(pipes))), &[]);
                }
            }
            ClassOf::Audio => {
                if let Some(playing) = attached.speaker {
                    let s = playing.speaker;
                    let high = matches!(attached.speed, xhci::Speed::High | xhci::Speed::Super);
                    let sound = Sound {
                        dci: playing.dci,
                        packet: s.packet,
                        interval_us: s.interval_us(high),
                        channels: s.channels,
                        sample_bytes: s.sample_bytes,
                        bits: s.bits,
                        rate: playing.rate,
                    };
                    self.tell(ClassOf::Audio, Message::Attached(device(What::Speaker(sound))), &[]);
                }
            }
        }
    }

    /// A class driver says it has (re)started: Welcome - with its
    /// buffer, to usbstorage - and every device of its class.
    fn welcome(&self, class: ClassOf, nonce: u32) {
        let mut given = [0u64; 1];
        let given_buffer = match class {
            ClassOf::Storage => &self.buffer,
            ClassOf::Audio => &self.sound,
            ClassOf::Hid => &None,
        };
        let count = match given_buffer {
            Some(buffer) => match taaj::duplicate(buffer.memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) {
                Ok(copy) => {
                    given[0] = copy;
                    1
                }
                Err(_) => 0,
            },
            None => 0,
        };
        self.tell(class, Message::Welcome { nonce }, &given[..count]);
        for in_use in self.devices.iter().flatten() {
            self.hand_over(&in_use.attached, class);
        }
    }

    /// The stick in `slot`, if usbstorage was handed one there.
    fn stick(&self, slot: u8) -> Option<Pipes> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.attached.storage
    }

    /// A message from a class driver: Hello, or a stick's request -
    /// checked against what was handed out, then done and answered.
    fn from_class(&mut self, class: ClassOf, message: Message) {
        let (seq, result) = match (class, message) {
            (_, Message::Hello { nonce }) => return self.welcome(class, nonce),
            (ClassOf::Storage, Message::Bulk { seq, slot, dci, at, length }) => {
                let result = match (self.stick(slot), &self.buffer) {
                    (Some(pipes), Some(buffer)) if class::bulk_allowed(&pipes, dci, at, length) => {
                        self.controller.bulk_at(slot, dci, buffer.physical + u64::from(at), length as usize).map(|n| n as u32)
                    }
                    _ => Err(refused(slot, "a transfer that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Audio, Message::Iso { seq, slot, dci, at, frames, frame, packets }) => match self.queue_batch(seq, slot, dci, at, frames, frame, packets) {
                Ok(()) => return, // answered when its last packet has gone
                Err(why) => (seq, Err(refused_to("usbaudio", slot, why))),
            },
            (ClassOf::Storage, Message::ClearStall { seq, slot, dci }) => {
                let result = match self.stick(slot) {
                    Some(pipes) if pipes.has(dci) => storage::clear_stall_on(&mut self.controller, &pipes, dci).map(|()| 0),
                    _ => Err(refused(slot, "an endpoint that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Storage, Message::Reset { seq, slot }) => {
                let result = match self.stick(slot) {
                    Some(pipes) => storage::reset_on(&mut self.controller, &pipes).map(|()| 0),
                    None => Err(refused(slot, "a device that is not its own")),
                };
                (seq, result)
            }
            _ => return,
        };
        self.tell(class, Message::Done { seq, result }, &[]);
    }
}

/// A request a class driver had no business asking: said, and answered
/// as a transfer that failed.
fn refused(slot: u8, what: &str) -> Failure {
    refused_to("usbstorage", slot, what)
}

fn refused_to(driver: &str, slot: u8, what: &str) -> Failure {
    println!("[usb] {driver} asked for {what} (slot {slot}) - refused");
    Failure::Code(0)
}

/// Classes worth a word in the log, for devices not driven.
fn class_name(class: u8) -> &'static str {
    match class {
        descriptor::CLASS_HID => "an input device without the boot protocol",
        descriptor::CLASS_STORAGE => "mass storage",
        descriptor::CLASS_HUB => "a hub",
        0x01 => "audio",
        0x02 | 0x0A => "a modem or network adapter",
        0x0E => "a camera",
        0xE0 => "a wireless adapter",
        _ => "a device of a class not driven here",
    }
}

impl Driver {
    /// Enumerates the device on `port`, and says what it is.
    fn attach(&mut self, port: u8) {
        if self.is_not_driven(port) || self.devices.iter().flatten().any(|d| d.attached.port == port) {
            return;
        }
        let attached = match device::attach(&mut self.controller, port) {
            Ok(attached) => attached,
            Err(why) => {
                println!("[usb] port {port}: {why}");
                return;
            }
        };
        self.adopt(attached);
    }

    /// Says what an enumerated device is, keeps it if it is driven, and
    /// hands it to its class driver. A hub is kept here, and each device
    /// on its ports enumerated and adopted in turn (K2, journal entry
    /// 260).
    fn adopt(&mut self, attached: Attached) {
        let port = Place(attached.port, attached.route);
        let (vendor, product, speed) = (attached.vendor, attached.product, attached.speed.name());
        let slot = usize::from(attached.slot) - 1;
        if attached.hub_ports > 0 {
            println!("[usb] port {port}: a hub ({vendor:04x}:{product:04x}, {speed}), {} ports", attached.hub_ports);
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0 });
            for below in 1..=attached.hub_ports {
                match device::attach_below(&mut self.controller, &attached, below) {
                    Ok(child) => self.adopt(child),
                    Err("nothing on the port") => {}
                    Err(why) => println!("[usb] port {}: {why}", Place(attached.port, descriptor::route_below(attached.route, below).unwrap_or(0))),
                }
            }
            return;
        }
        if attached.storage.is_some() {
            println!("[usb] port {port}: a stick ({vendor:04x}:{product:04x}, {speed}) - to usbstorage");
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0 });
            self.hand_over(&attached, ClassOf::Storage);
            return;
        }
        if let Some(playing) = attached.speaker {
            let s = playing.speaker;
            println!(
                "[usb] port {port}: a speaker ({vendor:04x}:{product:04x}, {speed}): {} channel(s), {}-bit, {} Hz, packets of {} bytes every {} us - to usbaudio",
                s.channels,
                s.bits,
                playing.rate,
                s.packet,
                s.interval_us(matches!(attached.speed, xhci::Speed::High | xhci::Speed::Super))
            );
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0 });
            self.hand_over(&attached, ClassOf::Audio);
            return;
        }
        if attached.functions.iter().all(Option::is_none) {
            match (attached.storage_problem, attached.speaker_problem) {
                (Some(why), _) => println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, mass storage - not driven: {why}"),
                (None, Some(why)) => println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, a speaker - not driven: {why}"),
                (None, None) => println!(
                    "[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, {} (class {:#04x}) - not driven",
                    class_name(attached.class),
                    attached.class
                ),
            }
            self.controller.disable_slot(attached.slot);
            if attached.route == 0 {
                self.set_not_driven(attached.port, true);
            }
            return;
        }
        for function in attached.functions.iter().flatten() {
            let what = match function.kind {
                Kind::Keyboard => "keyboard",
                Kind::Mouse => "mouse",
            };
            println!("[usb] port {port}: {what} ({vendor:04x}:{product:04x}, {speed}) ready");
        }
        self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0 });
        self.hand_over(&attached, ClassOf::Hid);
    }

    /// The device on root port `port` is gone - and, if it was a hub,
    /// every device behind it (K2).
    fn detach(&mut self, port: u8) {
        self.detach_below(port, 0);
    }

    /// The device at `route` below root port `port` is gone, and every
    /// device behind it if it was a hub: those whose route starts with
    /// `route`'s tiers (route 0: everything on the root port).
    fn detach_below(&mut self, port: u8, route: u32) {
        let tiers = (0..5).take_while(|n| route >> (4 * n) & 0xF != 0).count();
        let mask = (1u32 << (4 * tiers)) - 1;
        let within = |d: &&InUse| d.attached.port == port && d.attached.route & mask == route;
        while let Some(attached) = self.devices.iter().flatten().find(within).map(|d| d.attached) {
            self.let_go(&attached);
            println!("[usb] port {}: unplugged", Place(port, attached.route));
        }
    }

    /// A device's slot given back, and its class driver told.
    fn let_go(&mut self, attached: &Attached) {
        let slot = attached.slot;
        self.devices[usize::from(slot) - 1] = None;
        self.controller.disable_slot(slot);
        if attached.storage.is_some() {
            self.tell(ClassOf::Storage, Message::Detached { slot }, &[]);
        } else if attached.speaker.is_some() {
            self.tell(ClassOf::Audio, Message::Detached { slot }, &[]);
        } else if attached.functions.iter().any(Option::is_some) {
            self.tell(ClassOf::Hid, Message::Detached { slot }, &[]);
        }
    }

    /// A speaker's batch (K240): checked against what usbaudio was
    /// given, cut into packets (`audio::split`), queued. Its `Done` goes
    /// when the controller says its last packet has gone (`sent`).
    #[allow(clippy::too_many_arguments)]
    fn queue_batch(&mut self, seq: u32, slot: u8, dci: u8, at: u32, frames: u32, frame: u8, packets: u8) -> Result<(), &'static str> {
        let Some(sound) = self.sound.as_ref().map(|b| b.physical) else { return Err("a batch, with no sound buffer") };
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else {
            return Err("a device that is not its own");
        };
        let Some(playing) = in_use.attached.speaker else { return Err("a device that is not its own") };
        let high = matches!(in_use.attached.speed, xhci::Speed::High | xhci::Speed::Super);
        let s = playing.speaker;
        let given = Sound { dci: playing.dci, packet: s.packet, interval_us: s.interval_us(high), channels: s.channels, sample_bytes: s.sample_bytes, bits: s.bits, rate: playing.rate };
        if !class::iso_allowed(&given, dci, at, frames, frame, packets) {
            return Err("a batch that is not its own");
        }
        let queued: usize = in_use.batches.iter().flatten().map(|b| usize::from(b.packets)).sum();
        let Some(free) = in_use.batches.iter().position(Option::is_none) else { return Err("more batches than are queued at once") };
        if queued + usize::from(packets) > audio::QUEUED_MAX {
            return Err("more packets than are queued at once");
        }
        let mut lengths = [0usize; audio::BATCH_PACKETS_MAX];
        let n = audio::split(frames as usize, usize::from(packets), &mut lengths);
        for length in &mut lengths[..n] {
            *length *= usize::from(frame);
        }
        let last = self.controller.queue_isoch(slot, dci, sound + u64::from(at), &lengths[..n]).map_err(|_| "a batch the controller would not take")?;
        let in_use = self.devices[usize::from(slot) - 1].as_mut().expect("looked at above");
        in_use.batches[free] = Some(Batch { seq, last, packets, bytes: frames * u32::from(frame) });
        Ok(())
    }

    /// A speaker's packet went (K240): if it was a batch's last, that
    /// batch is answered - and any queued before it, whose events did not
    /// come (a controller may say only the last of several). An event for
    /// another packet is an error on it (a missed interval): not played,
    /// nothing to answer - the batch's own event follows.
    fn sent(&mut self, slot: u8, trb: u64, code: u8) {
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        let Some(index) = in_use.batches.iter().position(|b| b.is_some_and(|b| b.last == trb)) else { return };
        // Kept oldest first, with no gaps: the ones answered come off the
        // front.
        let mut answers = [None; BATCHES];
        answers[..=index].copy_from_slice(&in_use.batches[..=index]);
        in_use.batches.rotate_left(index + 1);
        for kept in &mut in_use.batches[BATCHES - index - 1..] {
            *kept = None;
        }
        for batch in answers.iter().flatten() {
            let result = if code == xhci::code::SUCCESS || batch.last != trb { Ok(batch.bytes) } else { Err(Failure::Code(code)) };
            self.tell(ClassOf::Audio, Message::Done { seq: batch.seq, result }, &[]);
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Port { port } => {
                let status = self.controller.port_status(port);
                self.controller.port_seen(port);
                if !status.connected {
                    self.set_not_driven(port, false);
                }
                match (status.connected, self.devices.iter().flatten().any(|d| d.attached.port == port)) {
                    (true, false) => self.attach(port),
                    (false, true) => self.detach(port),
                    _ => {}
                }
            }
            Event::Transfer { slot, endpoint, trb, code, .. } if self.is_speaker(slot, endpoint) => self.sent(slot, trb, code),
            Event::Transfer { slot, endpoint, code, remaining, .. } => self.report(slot, endpoint, code, remaining),
            Event::Command { .. } | Event::Other => {}
        }
    }

    fn is_speaker(&self, slot: u8, dci: u8) -> bool {
        self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref).and_then(|d| d.attached.speaker).is_some_and(|p| p.dci == dci)
    }

    /// A report from a device's interrupt endpoint: passed on to usbhid,
    /// and the next one asked for.
    fn report(&mut self, slot: u8, dci: u8, code: u8, remaining: u32) {
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        if in_use.attached.hub_ports > 0 && dci == in_use.attached.hub_status {
            let hub = in_use.attached;
            self.hub_report(hub, code, remaining);
            return;
        }
        let Some(function) = in_use.attached.function(dci) else { return };
        let asked = usize::from(function.packet).min(device::REPORT_MAX);
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            in_use.errors = 0;
            let length = asked.saturating_sub(remaining as usize);
            let got = self.controller.endpoint_data(slot, dci, length);
            let mut data = [0u8; class::REPORT_MAX];
            let n = got.len().min(class::REPORT_MAX);
            data[..n].copy_from_slice(&got[..n]);
            self.tell(ClassOf::Hid, Message::Report { slot, dci, length: n as u8, data }, &[]);
        } else {
            in_use.errors += 1;
            if in_use.errors > 10 {
                let attached = in_use.attached;
                println!("[usb] port {}: endpoint {dci} fails every time (code {code}) - let go", attached.port);
                self.let_go(&attached);
                return;
            }
            self.controller.recover_endpoint(slot, dci);
        }
        if self.controller.queue_in(slot, dci, asked).is_err() {
            println!("[usb] slot {slot}: endpoint {dci} cannot be asked again");
        }
    }

    /// A hub's status-change report (K2): a bit per port whose state
    /// changed since it was enumerated. Each is looked at - a device
    /// plugged in is enumerated and adopted, one taken out let go, with
    /// whatever was behind it - and the hub asked for its next report.
    fn hub_report(&mut self, hub: Attached, code: u8, remaining: u32) {
        let asked = device::hub_bitmap_bytes(hub.hub_ports);
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            let length = asked.saturating_sub(remaining as usize);
            let mut bitmap = [0u8; 2];
            let data = self.controller.endpoint_data(hub.slot, hub.hub_status, length);
            let n = data.len().min(2);
            bitmap[..n].copy_from_slice(&data[..n]);
            for port in 1..=hub.hub_ports {
                if bitmap[usize::from(port / 8)] & 1 << (port % 8) == 0 {
                    continue;
                }
                let Some(route) = descriptor::route_below(hub.route, port) else { continue };
                let place = Place(hub.port, route);
                let present = self.devices.iter().flatten().any(|d| d.attached.port == hub.port && d.attached.route == route);
                match device::hub_port_change(&mut self.controller, &hub, port) {
                    Ok((true, _)) if !present => match device::attach_below(&mut self.controller, &hub, port) {
                        Ok(child) => self.adopt(child),
                        Err(why) => println!("[usb] port {place}: {why}"),
                    },
                    Ok((false, _)) if present => self.detach_below(hub.port, route),
                    // Plugged in and out between two looks: it is not
                    // there now, and nothing was kept of it.
                    Ok(_) => {}
                    Err(why) => println!("[usb] port {place}: {why}"),
                }
            }
        } else {
            self.controller.recover_endpoint(hub.slot, hub.hub_status);
        }
        // The hub may have been let go above (its own root port gone).
        if self.devices.get(usize::from(hub.slot) - 1).is_some_and(Option::is_some)
            && self.controller.queue_in(hub.slot, hub.hub_status, asked).is_err()
        {
            println!("[usb] port {}: the hub cannot be asked for changes again", Place(hub.port, hub.route));
        }
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[usb] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Controller<Registers>, i64> {
    let is_xhci = (info.class, info.subclass, info.interface) == (xhci::CLASS, xhci::SUBCLASS, xhci::INTERFACE);
    // Where the registers begin in the mapping, and whether they all fit
    // in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    let needed = layout::needed(xhci::SLOTS, 0);
    if !is_xhci || !info.registers_in_memory() || !fits || (info.dma_size as usize) < needed {
        println!("[usb] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the controller's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    let controller = Controller::start(Registers { base, size, interrupt }, dma, interrupt.is_some()).map_err(|why| {
        println!("[usb] the controller would not start: {why}");
        5
    })?;
    println!(
        "[usb] xHCI {}.{:x} controller at {:02x}:{:02x}.{}: {} ports, {} scratchpad pages, {}",
        controller.version >> 8,
        controller.version & 0xFF,
        info.bus,
        info.device,
        info.function,
        controller.ports,
        controller.scratchpads,
        match (interrupt, info.msix) {
            (None, _) => "polled",
            (Some(_), true) => "MSI-X interrupts",
            (Some(_), false) => "MSI interrupts",
        }
    );
    Ok(controller)
}

fn main() -> i64 {
    // The controller's handle (K75: its registers and interrupt are
    // asked of it), its DMA memory (init's), its description, and the
    // class drivers' channels.
    let (Some(handle), Some(dma), Some(described), Some(hid), Some(storage_link)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    ) else {
        println!("[usb] started without its controller");
        return 1;
    };
    let mut pings = taaj::startup_handle(5);

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // Its description, then the sticks' buffer's physical address, with
    // the buffer (K78; init's, kept across restarts of this program).
    // Then the sound buffer's (K240), with the second handle.
    let (description, buffer, sound) = match taaj::receive(described, &mut message, &mut handles) {
        Ok((n, given)) => {
            let word = |at: usize| message.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
            let tail = n.saturating_sub(PciDeviceInfo::SIZE);
            let (buffer, sound) = match (tail, given) {
                (8, 1) => (word(PciDeviceInfo::SIZE).map(|physical| Buffer { memory: handles[0], physical }), None),
                (16, 2) => (
                    word(PciDeviceInfo::SIZE).map(|physical| Buffer { memory: handles[0], physical }),
                    word(PciDeviceInfo::SIZE + 8).map(|physical| Buffer { memory: handles[1], physical }),
                ),
                _ => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                    (None, None)
                }
            };
            (&message[..n.min(PciDeviceInfo::SIZE)], buffer, sound)
        }
        Err(_) => (&[][..], None, None),
    };
    let sound = sound.filter(|b| taaj::memory_size(b.memory).is_ok_and(|size| size as usize >= audio::BUFFER));
    let audio_link = taaj::startup_handle(6);
    if sound.is_none() || audio_link.is_none() {
        println!("[usb] no sound buffer or no usbaudio: speakers not driven");
    }
    let buffer = buffer.filter(|b| taaj::memory_size(b.memory).is_ok_and(|size| size as usize >= storage::BUFFER));
    if buffer.is_none() {
        println!("[usb] no buffer for sticks: sticks not driven");
    }
    let Some(mut info) = PciDeviceInfo::from_bytes(description) else {
        println!("[usb] no usable device description");
        return 2;
    };
    // Its registers in BAR 0; MSI first, else MSI-X, else polled. MSI
    // first: an xHCI controller's MSI-X table is usually in BAR 0 among
    // its registers, and with MSI the kernel hands the whole BAR over
    // (MSI-X then stays off for good). Only a controller without MSI
    // (QEMU's `qemu-xhci`) gets MSI-X, and the BAR cut short at the
    // table; `start` checks that its registers are all before the cut.
    // (Until K75 the kernel knew this.)
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSI, abi::device::MSIX], "usb") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[usb] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let controller = match start(&info, registers, dma, interrupt) {
        Ok(controller) => controller,
        Err(code) => return code,
    };
    let mut driver = Driver {
        controller,
        devices: [const { None }; xhci::SLOTS as usize],
        hid,
        storage: storage_link,
        audio: audio_link.filter(|_| sound.is_some()),
        buffer,
        sound,
        not_driven: [0; 4],
    };
    // A class driver still running from before this program started
    // again: everything it was handed is gone (nonce 0: not an answer).
    // One starting now says Hello and is welcomed in turn.
    driver.welcome(ClassOf::Hid, 0);
    driver.welcome(ClassOf::Storage, 0);
    if driver.audio.is_some() {
        driver.welcome(ClassOf::Audio, 0);
    }

    // What is plugged in already. A controller may say so with a port
    // event for each once it runs, or may not (QEMU's drops the events
    // of a reset, which happen while it is stopped): so the ports are
    // looked at once, here. A device found both ways is attached once.
    for port in 1..=driver.controller.ports {
        if driver.controller.port_status(port).connected {
            driver.controller.port_seen(port);
            driver.attach(port);
        }
    }
    loop {
        driver.controller.interrupt_seen();
        while let Some(event) = driver.controller.next_event() {
            driver.event(event);
        }

        // The controller, the class drivers, or init's pings; a polled
        // controller every tick.
        let mut waiting = [hid, storage_link, driver.audio.unwrap_or(0), 0, 0];
        let mut length = if driver.audio.is_some() { 3 } else { 2 };
        let classes = length;
        let ping_at = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        if let Some(line) = interrupt {
            waiting[length] = line;
            length += 1;
        }
        let ready = match interrupt {
            None => taaj::object_wait_until(&waiting[..length], taaj::ticks() + 1),
            Some(_) => taaj::object_wait(&waiting[..length]).map(Some),
        };
        match ready {
            Ok(Some(n)) if n < classes => {
                let (class, channel) = match n {
                    0 => (ClassOf::Hid, hid),
                    1 => (ClassOf::Storage, storage_link),
                    _ => (ClassOf::Audio, waiting[2]),
                };
                match taaj::receive(channel, &mut message, &mut handles) {
                    Ok((got, given)) => {
                        for &handle in &handles[..given] {
                            let _ = taaj::close(handle);
                        }
                        if let Some(m) = Message::decode(&message[..got]) {
                            driver.from_class(class, m);
                        }
                    }
                    // init keeps both ends: closed only as the system
                    // goes down.
                    Err(Error::PeerClosed) => return 0,
                    Err(_) => return 3,
                }
            }
            Ok(Some(n)) if n == ping_at && pings.is_some() => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(Some(_)) => {
                // The interrupt: taken, so the next can come. The
                // controller is told at the top.
                if let Some(line) = interrupt {
                    if taaj::interrupt_wait(line).is_err() {
                        return 3;
                    }
                }
            }
            Ok(None) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
