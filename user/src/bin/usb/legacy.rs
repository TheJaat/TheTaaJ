//! usb on an older controller (K76): EHCI (USB 2.0) through
//! `usb::ehci`, behind the `usb::host::Host` it shares with UHCI.
//!
//! The same program and the same class drivers as on xHCI: the
//! controller is what init's description says, and `main` comes here
//! for one that is not xHCI. Keyboards and mice go to usbhid, sticks to
//! usbstorage, over the same channels and messages - a device's "slot"
//! its address, its endpoints xHCI's numbers (`host::dci`). What is not
//! driven here yet (hubs, report-protocol HID, serial and network
//! adapters, radios, speakers, selective suspend, the IOMMU's lent
//! memory) is said in the log and in the journal's Not done.
//!
//! A full- or low-speed device on an EHCI port is the companion's: the
//! port is handed over, and the companion's own usb drives it.

use super::{map, refused, Buffer, ClassOf, Registers};
use abi::PciDeviceInfo;
use taaj::{println, Error, Handle};
use usb::class::{self, Message, What, MESSAGE_MAX};
use usb::device::Kind;
use usb::ehci::{self, firmware};
use usb::xhci::Bus;
use usb::host::{self, Found, Host, Pipe, Reset};
use usb::storage::Pipes;
use usb::xhci::Dma;

/// Failed reports in a row before a keyboard or mouse is let go.
const ERRORS_MAX: u32 = 8;

struct Function {
    kind: Kind,
    pipe: Pipe,
    dci: u8,
    packet: u16,
    errors: u32,
}

struct Device {
    found: Found,
    port: u8,
    functions: [Option<Function>; 2],
    stick: Option<(Pipes, Pipe, Pipe)>,
}

struct Driver<H: Host> {
    host: H,
    name: &'static str,
    devices: [Option<Device>; host::ADDRESSES as usize],
    hid: Handle,
    storage: Handle,
    buffer: Option<Buffer>,
    interrupt: Option<Handle>,
    /// Ports whose device is not driven, or is the companion's: left
    /// alone until their connection changes.
    passed: u32,
    /// The port of each address a device not driven may still answer at
    /// (0: none): it keeps its address until it is reset or unplugged, so
    /// no other device is given it meanwhile.
    held: [u8; host::ADDRESSES as usize],
}

impl<H: Host> Driver<H> {
    fn tell(&self, class: ClassOf, message: Message, handles: &[Handle]) {
        let channel = if class == ClassOf::Storage { self.storage } else { self.hid };
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        if taaj::send(channel, &out[..n], handles).is_err() {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }

    fn device_of(found: &Found, port: u8, what: What) -> class::Device {
        class::Device { slot: found.address, port, route: 0, speed: found.speed.id(), vendor: found.vendor, product: found.product, what }
    }

    fn hand_over(&self, device: &Device, class: ClassOf) {
        match class {
            ClassOf::Hid => {
                for f in device.functions.iter().flatten() {
                    let what = match f.kind {
                        Kind::Mouse => What::Mouse { dci: f.dci, packet: f.packet },
                        _ => What::Keyboard { dci: f.dci, packet: f.packet },
                    };
                    self.tell(ClassOf::Hid, Message::Attached(Self::device_of(&device.found, device.port, what)), &[]);
                }
            }
            _ => {
                if let Some((pipes, _, _)) = device.stick {
                    self.tell(ClassOf::Storage, Message::Attached(Self::device_of(&device.found, device.port, What::Stick(pipes))), &[]);
                }
            }
        }
    }

    fn welcome(&self, class: ClassOf, nonce: u32) {
        let mut given = [0u64; 1];
        let mut count = 0;
        if class == ClassOf::Storage {
            if let Some(buffer) = &self.buffer {
                if let Ok(copy) = taaj::duplicate(buffer.memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) {
                    given[0] = copy;
                    count = 1;
                }
            }
        }
        self.tell(class, Message::Welcome { nonce }, &given[..count]);
        for device in self.devices.iter().flatten() {
            self.hand_over(device, class);
        }
    }

    fn stick(&self, slot: u8) -> Option<(Pipes, Pipe, Pipe)> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.stick
    }

    fn from_class(&mut self, class: ClassOf, message: Message, memory: Option<Handle>) {
        let (seq, result) = match (class, message) {
            (_, Message::Hello { nonce }) => return self.welcome(class, nonce),
            // No IOMMU mapping of a client's memory here: Ok(0), "never
            // here", and usbstorage copies through its buffer from then
            // on. The memory goes back with the answer.
            (ClassOf::Storage, Message::Lend { seq, .. }) => {
                self.tell(class, Message::Done { seq, result: Ok(0) }, memory.as_slice());
                return;
            }
            (ClassOf::Storage, Message::BulkLent { seq, slot, .. }) => (seq, Err(refused(slot, "a transfer of memory it did not lend"))),
            (ClassOf::Storage, Message::Unlend { seq, .. }) => (seq, Ok(0)),
            (ClassOf::Storage, Message::Bulk { seq, slot, dci, at, length }) => {
                let result = match (self.stick(slot), &self.buffer) {
                    (Some((pipes, out, inward)), Some(buffer)) if class::bulk_allowed(&pipes, dci, at, length) => {
                        let pipe = if dci == pipes.in_dci { inward } else { out };
                        self.host.bulk(pipe, buffer.physical + u64::from(at), length as usize).map(|n| n as u32)
                    }
                    _ => Err(refused(slot, "a transfer that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Storage, Message::ClearStall { seq, slot, dci }) => {
                let result = match (self.stick(slot), self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref)) {
                    (Some((pipes, out, inward)), Some(device)) if pipes.has(dci) => {
                        let (pipe, address) = if dci == pipes.in_dci { (inward, pipes.in_address) } else { (out, pipes.out_address) };
                        let control = device.found.control();
                        let cleared = self.host.control(control, usb::descriptor::clear_halt(address), &[]);
                        // DATA0 again on both sides, whatever the device said.
                        self.host.reset_toggle(pipe);
                        cleared.map(|_| 0)
                    }
                    _ => Err(refused(slot, "an endpoint that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Storage, Message::Reset { seq, slot }) => {
                let result = match (self.stick(slot), self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref)) {
                    (Some((pipes, _, _)), Some(device)) => {
                        let control = device.found.control();
                        self.host.control(control, usb::descriptor::bulk_only_reset(pipes.interface), &[]).map(|_| 0)
                    }
                    _ => Err(refused(slot, "a device that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Hid, Message::Dump) => {
                match self.interrupt {
                    Some(line) => {
                        if let Err(error) = taaj::kernel_dump(line) {
                            println!("[{}] the kernel would not dump its state: {error:?}", self.name);
                        }
                    }
                    None => println!("[{}] Ctrl+Alt+SysRq: this controller is polled - no interrupt to ask the kernel with", self.name),
                }
                return;
            }
            _ => {
                if let Some(memory) = memory {
                    let _ = taaj::close(memory);
                }
                return;
            }
        };
        self.tell(class, Message::Done { seq, result }, &[]);
    }

    fn on_port(&self, port: u8) -> Option<usize> {
        self.devices.iter().position(|d| d.as_ref().is_some_and(|d| d.port == port))
    }

    fn passed(&self, port: u8) -> bool {
        self.passed & (1 << port.min(31)) != 0
    }

    /// The device on `port` reset, enumerated, and handed to its class
    /// driver - or to the companion, or said not driven.
    fn attach(&mut self, port: u8) {
        if self.passed(port) || self.on_port(port).is_some() {
            return;
        }
        let name = self.name;
        let speed = match self.host.reset_port(port) {
            Ok(Reset::Device(speed)) => speed,
            Ok(Reset::Companion(speed)) => {
                println!("[{name}] port {port}: a {} device - handed to the companion controller", speed.name());
                self.passed |= 1 << port.min(31);
                return;
            }
            Err(why) => {
                println!("[{name}] port {port}: {why}");
                self.passed |= 1 << port.min(31);
                return;
            }
        };
        let Some(free) = (0..self.devices.len()).find(|&n| self.devices[n].is_none() && self.held[n] == 0) else {
            println!("[{name}] port {port}: no address left");
            return;
        };
        let address = free as u8 + 1;
        let found = match host::enumerate(&mut self.host, speed, address) {
            Ok(found) => found,
            Err(why) => {
                println!("[{name}] port {port}: {why}");
                self.let_go(free, port);
                return;
            }
        };
        let (vendor, product, speed) = (found.vendor, found.product, found.speed.name());
        if let Some(why) = found.problem {
            println!("[{name}] port {port}: {vendor:04x}:{product:04x}, {speed} (class {:#04x}) - not driven: {why}", found.class);
            self.let_go(free, port);
            return;
        }
        let mut device = Device { found, port, functions: [None, None], stick: None };
        for (n, f) in found.functions.iter().enumerate() {
            let Some(f) = f else { continue };
            let packet = host::packet_of(f.endpoint.1);
            let opened = self.host.open(found.target(f.endpoint.0, packet), Some(f.endpoint.2)).and_then(|pipe| {
                self.host.queue_in(pipe, usize::from(packet).min(usb::device::REPORT_MAX))?;
                Ok(pipe)
            });
            match opened {
                Ok(pipe) => {
                    let what = if f.kind == Kind::Mouse { "mouse" } else { "keyboard" };
                    println!("[{name}] port {port}: {what} ({vendor:04x}:{product:04x}, {speed}) ready");
                    device.functions[n] = Some(Function { kind: f.kind, pipe, dci: host::dci(f.endpoint.0), packet, errors: 0 });
                }
                Err(why) => println!("[{name}] port {port}: {vendor:04x}:{product:04x}: {why}"),
            }
        }
        if let Some(s) = found.stick {
            let out = self.host.open(found.target(s.out.0, host::packet_of(s.out.1)), None);
            let inward = self.host.open(found.target(s.inward.0, host::packet_of(s.inward.1)), None);
            match (out, inward) {
                (Ok(out), Ok(inward)) => {
                    let pipes = Pipes { slot: address, interface: s.interface, out_dci: host::dci(s.out.0), in_dci: host::dci(s.inward.0), out_address: s.out.0, in_address: s.inward.0 };
                    println!("[{name}] port {port}: a stick ({vendor:04x}:{product:04x}, {speed}) - to usbstorage");
                    device.stick = Some((pipes, out, inward));
                }
                (out, inward) => println!("[{name}] port {port}: {vendor:04x}:{product:04x}: {}", out.and(inward).err().unwrap_or("not opened")),
            }
        }
        if device.functions.iter().all(Option::is_none) && device.stick.is_none() {
            self.let_go(free, port);
            return;
        }
        let class = if device.stick.is_some() { ClassOf::Storage } else { ClassOf::Hid };
        self.hand_over(&device, class);
        self.devices[free] = Some(device);
    }

    /// A device not driven: its pipes closed, its port left alone and
    /// its address held until the port changes.
    fn let_go(&mut self, n: usize, port: u8) {
        self.host.close_device(n as u8 + 1);
        self.held[n] = port;
        self.passed |= 1 << port.min(31);
    }

    fn detach(&mut self, port: u8) {
        self.passed &= !(1 << port.min(31));
        for held in self.held.iter_mut().filter(|held| **held == port) {
            *held = 0;
        }
        let Some(n) = self.on_port(port) else { return };
        let Some(device) = self.devices[n].take() else { return };
        self.host.close_device(device.found.address);
        let class = if device.stick.is_some() { ClassOf::Storage } else { ClassOf::Hid };
        self.tell(class, Message::Detached { slot: device.found.address }, &[]);
        println!("[{}] port {port}: unplugged", self.name);
    }

    fn ports(&mut self) {
        for port in 1..=self.host.ports() {
            if !self.host.changed(port) {
                continue;
            }
            let connected = self.host.connected(port);
            if self.on_port(port).is_some() || self.passed(port) {
                self.detach(port);
            }
            if connected {
                self.attach(port);
            }
        }
    }

    /// Each keyboard's and mouse's report that came, passed on and
    /// asked for again.
    fn reports(&mut self) {
        let mut gone = None;
        for n in 0..self.devices.len() {
            for k in 0..2 {
                let Some(device) = self.devices[n].as_mut() else { continue };
                let Some(f) = device.functions[k].as_mut() else { continue };
                let Some(result) = self.host.poll(f.pipe) else { continue };
                let (slot, dci, pipe, packet) = (device.found.address, f.dci, f.pipe, f.packet);
                match result {
                    Ok(length) => {
                        f.errors = 0;
                        let mut data = [0u8; class::REPORT_MAX];
                        let length = length.min(data.len());
                        data[..length].copy_from_slice(&self.host.in_data(pipe, length)[..length]);
                        self.tell(ClassOf::Hid, Message::Report { slot, dci, length: length as u8, data }, &[]);
                    }
                    Err(_) => {
                        f.errors += 1;
                        if f.errors >= ERRORS_MAX {
                            gone = Some((n, device.port));
                            continue;
                        }
                    }
                }
                let _ = self.host.queue_in(pipe, usize::from(packet).min(usb::device::REPORT_MAX));
            }
        }
        if let Some((n, port)) = gone {
            println!("[{}] port {port}: its reports only fail - let go", self.name);
            self.detach(port);
            self.let_go(n, port);
        }
    }
}

/// The controller's configuration space for the firmware hand-off: read
/// through its device handle, written through a window this program
/// asks the kernel for on the legacy support capability's 8 bytes - made
/// at the first write, refused if the capability lies under one the
/// kernel keeps.
struct Space {
    device: Handle,
    window: Option<Handle>,
    asked: bool,
}

impl Space {
    fn window(&mut self, offset: u8) -> Option<Handle> {
        if !self.asked {
            self.asked = true;
            self.window = taaj::device::config_window(self.device, u16::from(offset & !3), 8).ok();
        }
        self.window
    }
}

impl firmware::Config for Space {
    fn read32(&mut self, offset: u8) -> u32 {
        // Unreadable: no capability there.
        taaj::device::config_read(self.device, u64::from(offset), 4).map_or(0, |word| word as u32)
    }

    fn write8(&mut self, offset: u8, value: u8) -> bool {
        self.window(offset).is_some_and(|window| taaj::device::config_write(window, u16::from(offset), 1, u32::from(value)).is_ok())
    }

    fn write32(&mut self, offset: u8, value: u32) -> bool {
        self.window(offset).is_some_and(|window| taaj::device::config_write(window, u16::from(offset), 4, value).is_ok())
    }
}

/// The controller taken from the firmware before it is reset (EHCI 1.0,
/// 5.1), and what came of it said.
fn take_from_firmware(name: &str, device: Handle, registers: &mut Registers) {
    let eecp = (registers.read(ehci::cap::HCCPARAMS) >> ehci::cap::EECP_SHIFT) as u8;
    if eecp < 0x40 {
        return;
    }
    let mut space = Space { device, window: None, asked: false };
    let how = firmware::take(&mut space, eecp, taaj::ticks, || taaj::sleep(1));
    match how {
        firmware::HandOff::Taken => println!("[{name}] the firmware let go of the controller (USB legacy support)"),
        firmware::HandOff::Forced => println!("[{name}] the firmware did not let go of the controller in a second: taken from it by force, its SMIs off"),
        firmware::HandOff::NotWritten(true) => {
            println!("[{name}] the firmware holds the controller (USB legacy support) and its capability could not be written: its SMIs may fight this driver")
        }
        _ => {}
    }
    if let Some(window) = space.window {
        let _ = taaj::close(window);
    }
}

/// An EHCI controller's usb: its registers in BAR 0, then the same loop
/// as xHCI's - the class drivers, init's pings, power's policy (read
/// and not followed: no selective suspend here yet).
#[allow(clippy::too_many_arguments)]
pub fn run(info: &PciDeviceInfo, device: Handle, registers: Handle, dma: Handle, interrupt: Option<Handle>, links: (Handle, Handle), pings: Option<Handle>, buffer: Option<Buffer>) -> i64 {
    let name = "usb";
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !info.registers_in_memory() || !fits || (info.dma_size as usize) < ehci::layout::NEEDED {
        println!("[{name}] no usable device description");
        return 2;
    }
    let page = match map(registers, "the controller's registers") {
        Ok(page) => page,
        Err(code) => return code,
    };
    let memory = match map(dma, "the DMA memory") {
        Ok(memory) => memory,
        Err(code) => return code,
    };
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    let mut registers = Registers { base, size, interrupt };
    take_from_firmware(name, device, &mut registers);
    let controller = match ehci::Controller::start(registers, dma, interrupt.is_some()) {
        Ok(controller) => controller,
        Err(why) => {
            println!("[{name}] the controller would not start: {why}");
            return 5;
        }
    };
    println!(
        "[{name}] EHCI {}.{:x} controller at {:02x}:{:02x}.{}: {} ports, {} companion controllers, {}",
        controller.version >> 8,
        controller.version & 0xFF,
        info.bus,
        info.device,
        info.function,
        controller.ports,
        controller.companions,
        if interrupt.is_some() { "interrupts" } else { "polled" }
    );
    serve(Driver { host: controller, name, devices: [const { None }; host::ADDRESSES as usize], hid: links.0, storage: links.1, buffer, interrupt, passed: 0, held: [0; host::ADDRESSES as usize] }, pings)
}

fn serve<H: Host>(mut driver: Driver<H>, mut pings: Option<Handle>) -> i64 {
    let (hid, storage) = (driver.hid, driver.storage);
    driver.welcome(ClassOf::Hid, 0);
    driver.welcome(ClassOf::Storage, 0);
    // What is plugged in already: its change seen, so not twice.
    for port in 1..=driver.host.ports() {
        let _ = driver.host.changed(port);
        if driver.host.connected(port) {
            driver.attach(port);
        }
    }
    let mut policy = taaj::startup_handle(devices::usb_power::BUS_HANDLE);
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut leaked = 0;
    loop {
        driver.host.interrupt_seen();
        if driver.host.leaked() != leaked {
            leaked = driver.host.leaked();
            println!("[{}] {leaked} queue heads given up: the controller never said it was done with them (async advance)", driver.name);
        }
        driver.ports();
        driver.reports();
        let mut waiting = [hid, storage, 0, 0, 0];
        let mut length = 2;
        let (ping_at, policy_at) = (length, length + usize::from(pings.is_some()));
        for channel in [pings, policy, driver.interrupt].into_iter().flatten() {
            waiting[length] = channel;
            length += 1;
        }
        // Every tick at least: an interrupt endpoint's packet is seen
        // here, the controller's interrupt or not.
        match taaj::object_wait_until(&waiting[..length], taaj::ticks() + 1) {
            Ok(Some(n)) if n < 2 => {
                let class = if n == 0 { ClassOf::Hid } else { ClassOf::Storage };
                match taaj::receive(waiting[n], &mut message, &mut handles) {
                    Ok((got, given)) => {
                        let m = Message::decode(&message[..got]);
                        let memory = match m {
                            Some(Message::Lend { .. }) if given == 1 && class == ClassOf::Storage => Some(handles[0]),
                            _ => None,
                        };
                        for &handle in &handles[usize::from(memory.is_some())..given] {
                            let _ = taaj::close(handle);
                        }
                        match m {
                            Some(m) => driver.from_class(class, m, memory),
                            None => {
                                if let Some(memory) = memory {
                                    let _ = taaj::close(memory);
                                }
                            }
                        }
                    }
                    Err(Error::PeerClosed) => return 0,
                    Err(_) => return 3,
                }
            }
            Ok(Some(n)) if pings.is_some() && n == ping_at => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(Some(n)) if policy.is_some() && n == policy_at => match taaj::receive(waiting[n], &mut message, &mut handles) {
                Ok((_, given)) => {
                    for &handle in &handles[..given] {
                        let _ = taaj::close(handle);
                    }
                }
                Err(_) => policy = None,
            },
            Ok(Some(_)) => {
                if let Some(line) = driver.interrupt {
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

/// Whether the description is of a controller this module drives.
pub fn drives(info: &PciDeviceInfo) -> bool {
    (info.class, info.subclass, info.interface) == (ehci::CLASS, ehci::SUBCLASS, ehci::INTERFACE)
}
