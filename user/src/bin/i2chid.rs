//! i2chid - a laptop's touchpad on I2C (i2c-hid-1, K220).
//!
//! Startup handles, from init (i2chid.service):
//!   0  i2chid.devices: a message per Intel Serial IO I2C controller -
//!      its PciDeviceInfo, with its device handle (BAR 0 asked of it)
//!   1  the display's channel: pointer reports (abi::display::POINTER),
//!      as hid and usbhid send
//!
//! What is on a controller only the firmware says: power, which runs
//! the AML interpreter, is asked through "power.watch"
//! (abi::power::I2C_HID) - each touchpad's controller, address, speed,
//! HID descriptor register and the controller's SCL counts
//! (devices::i2c_hid). For each touchpad on one of this driver's
//! controllers:
//!
//! - the controller is let out of Intel's reset and set up as master
//!   (hid::designware), with the firmware's counts or ones worked out
//!   from the chipset's clock;
//! - the device is started (HID descriptor, power on, reset:
//!   hid::i2c), its report descriptor read and parsed (hid::report),
//!   and a precision touchpad switched to its own reports (Input Mode
//!   3) - else it stays a mouse;
//! - its input register is read every tick (10 ms): its interrupt is a
//!   GPIO pin of the chipset, whose driver TheTaaJ does not have yet,
//!   so the driver polls. A touchpad's report becomes fingers
//!   (report::Frames), the fingers a mouse's motion, wheel and clicks
//!   (hid::touchpad); a mouse's report goes as it is.
//!
//! Nothing here has met a real touchpad: QEMU has no I2C controller a
//! PC would, nor a HID-over-I2C device. The parts are host-tested in
//! hid (a simulated DesignWare controller with a touchpad on it) and
//! devices (the firmware's description, on a hand-made table).

#![no_std]
#![no_main]

extern crate alloc;

use abi::display::Pointer;
use abi::PciDeviceInfo;
use alloc::vec::Vec;
use devices::i2c_hid::{self, Touchpad};
use hid::designware::{self, lpss, Controller, Counts, Speed};
use hid::i2c::Device;
use hid::report::{self, Descriptor, Frames};
use hid::touchpad::{self, Motion};
use taaj::{println, Handle};

taaj::program!(main);

/// The DesignWare registers, mapped.
struct Mapped(*mut u8);

impl designware::Registers for Mapped {
    fn read(&mut self, register: usize) -> u32 {
        // SAFETY: `register` is one of hid::designware::reg's or lpss's
        // offsets, all inside BAR 0's first page, which `start` mapped.
        unsafe { self.0.add(register).cast::<u32>().read_volatile() }
    }
    fn write(&mut self, register: usize, value: u32) {
        // SAFETY: as `read`.
        unsafe { self.0.add(register).cast::<u32>().write_volatile(value) }
    }
    fn pause(&mut self) {
        taaj::yield_now();
    }
    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// How long power has to answer: it answers once its firmware's AML is
/// loaded, a second or two under emulation.
const ASK_PATIENCE: u64 = 15 * abi::TICKS_PER_SECOND;
/// Reads that fail in a row before a device is given up on.
const FAILURES_MAX: u32 = 100;

/// One touchpad, started.
struct Pad {
    path: alloc::string::String,
    device: Device<Controller<Mapped>>,
    descriptor: Descriptor,
    /// For a precision touchpad in its own mode: its frames and motion.
    touch: Option<(Frames, Motion)>,
    buttons: u8,
    failures: u32,
}

fn main() -> i64 {
    let (Some(controllers_in), Some(pointer_out)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[i2chid] started without its handles");
        return 1;
    };
    let controllers = controllers(controllers_in);
    if controllers.is_empty() {
        println!("[i2chid] no I2C controller given");
        return 0;
    }
    let Some(found) = ask_power() else { return 0 };
    let mut pads = Vec::new();
    for (info, handle) in &controllers {
        let on_it: Vec<&Touchpad> = found.iter().filter(|t| info.bus == 0 && t.pci == Some((info.device, info.function))).collect();
        if on_it.is_empty() {
            println!("[i2chid] {:02x}:{:02x}.{} ({:04x}:{:04x}): nothing on it the firmware describes", info.bus, info.device, info.function, info.vendor_id, info.device_id);
            continue;
        }
        // One controller per touchpad: the driver owns the controller, and
        // a laptop has one device on each (the touchpad, a touchscreen).
        let touchpad = on_it[0];
        if on_it.len() > 1 {
            println!("[i2chid] {:02x}.{}: {} devices on one controller - only {} driven", info.device, info.function, on_it.len(), touchpad.path);
        }
        match start(info, *handle, touchpad) {
            Ok(pad) => pads.push(pad),
            Err(why) => println!("[i2chid] {}: not started - {why}", touchpad.path),
        }
    }
    if pads.is_empty() {
        return 0;
    }
    let mut input = alloc::vec![0u8; 1024];
    loop {
        for pad in pads.iter_mut().filter(|p| p.failures < FAILURES_MAX) {
            read(pad, &mut input, pointer_out);
        }
        if pads.iter().all(|p| p.failures >= FAILURES_MAX) {
            println!("[i2chid] every touchpad given up on");
            return 3;
        }
        taaj::sleep(1);
    }
}

/// The controllers init sent: every message waiting on the channel.
fn controllers(channel: Handle) -> Vec<(PciDeviceInfo, Handle)> {
    let mut list = Vec::new();
    let mut message = [0u8; PciDeviceInfo::SIZE + 8];
    let mut handles = [0u64; 2];
    while let Ok(Some(_)) = taaj::poll(&[channel]) {
        let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { break };
        match (PciDeviceInfo::from_bytes(&message[..n]), count) {
            (Some(info), 1) => list.push((info, handles[0])),
            _ => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
        }
    }
    list
}

/// power's answer to I2C_HID, through power.watch.
fn ask_power() -> Option<Vec<Touchpad>> {
    let Some(watch) = taaj::services().and_then(|s| s.lookup("power.watch").ok()) else {
        println!("[i2chid] no power.watch to ask what the firmware describes");
        return None;
    };
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(watch, &[abi::power::I2C_HID], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        println!("[i2chid] power.watch did not take the question");
        return None;
    }
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut message, &mut [], taaj::ticks() + ASK_PATIENCE);
    let _ = taaj::close(answer);
    let Ok((n, _)) = got else {
        println!("[i2chid] power did not answer what the firmware describes");
        return None;
    };
    match i2c_hid::decode(&message[..n]) {
        Some(list) if list.is_empty() => {
            println!("[i2chid] the firmware describes no HID-over-I2C device");
            None
        }
        Some(list) => Some(list),
        None => {
            println!("[i2chid] power's answer is not one ({n} bytes)");
            None
        }
    }
}

/// The SCL counts for both speeds: the firmware's where it gave them,
/// else from the chipset's clock.
fn counts(device_id: u16, touchpad: &Touchpad, speed: Speed) -> Counts {
    let clock = lpss::clock_khz(device_id);
    let pick = |given: Option<i2c_hid::Counts>, speed| given.map_or_else(|| designware::scl_counts(clock, speed), |(h, l, _)| (u32::from(h), u32::from(l)));
    let hold = match speed {
        Speed::Fast => touchpad.fast,
        Speed::Standard => touchpad.standard,
    };
    Counts { standard: pick(touchpad.standard, Speed::Standard), fast: pick(touchpad.fast, Speed::Fast), sda_hold: hold.map(|(_, _, h)| u32::from(h)) }
}

fn start(info: &PciDeviceInfo, handle: Handle, touchpad: &Touchpad) -> Result<Pad, alloc::string::String> {
    let (registers, bar) = taaj::device::bar(handle, 0).map_err(|e| alloc::format!("no BAR 0 ({e:?})"))?;
    if bar.io || bar.size < 0x1000 {
        return Err("its BAR 0 is not a page of memory".into());
    }
    let base = taaj::memory_map(registers, true).map_err(|e| alloc::format!("BAR 0 cannot be mapped ({e:?})"))?;
    let mut mapped = Mapped(base);
    // Out of Intel's reset first: held, the registers read nothing.
    designware::Registers::write(&mut mapped, lpss::RESETS, lpss::RESETS_RELEASED);
    let speed = if touchpad.speed >= 400_000 { Speed::Fast } else { Speed::Standard };
    let counts = counts(info.device_id, touchpad, speed);
    let controller = Controller::start_counted(mapped, counts, speed).map_err(alloc::string::String::from)?;
    let (tx, rx) = controller.depths();
    println!(
        "[i2chid] {:02x}.{}: a DesignWare controller (FIFOs {tx}/{rx}), {} kHz, SCL {}/{} {}",
        info.device,
        info.function,
        touchpad.speed / 1000,
        if speed == Speed::Fast { counts.fast.0 } else { counts.standard.0 },
        if speed == Speed::Fast { counts.fast.1 } else { counts.standard.1 },
        if touchpad.fast.is_some() || touchpad.standard.is_some() { "(the firmware's)" } else { "(from the clock)" }
    );
    let mut device = Device::start(controller, touchpad.address, touchpad.descriptor_register).map_err(|f| alloc::format!("the device at {:#x} did not start ({f:?})", touchpad.address))?;
    let mut bytes = alloc::vec![0u8; usize::from(device.descriptor.report_descriptor_length)];
    let raw = device.report_descriptor(&mut bytes).map_err(|f| alloc::format!("its report descriptor could not be read ({f:?})"))?;
    let descriptor = Descriptor::parse(raw).map_err(|e| alloc::format!("its report descriptor is not one ({e:?})"))?;
    let (vendor, product) = (device.descriptor.vendor, device.descriptor.product);
    // A precision touchpad: its own reports asked for. If that fails it
    // stays in mouse mode, which every one of them has.
    let mut touch = None;
    if let Some((x_min, x_max)) = touchpad::x_range(&descriptor) {
        let mut report = [0u8; 16];
        match touchpad::input_mode_report(&descriptor, &mut report).map(|(id, n)| device.set_feature(id, &report[..n])) {
            Some(Ok(())) => touch = Some((Frames::new(), Motion::new(x_min, x_max))),
            Some(Err(f)) => println!("[i2chid] {}: Input Mode not set ({f:?}) - read as a mouse", touchpad.path),
            None => println!("[i2chid] {}: no Input Mode feature - read as a mouse", touchpad.path),
        }
    }
    println!(
        "[i2chid] {}: {vendor:04x}:{product:04x} at {:#x}, {} - {}",
        touchpad.path,
        touchpad.address,
        if touch.is_some() { "a precision touchpad" } else { "a mouse's reports" },
        "polled every 10 ms (no GPIO driver for its interrupt yet)"
    );
    Ok(Pad { path: touchpad.path.clone(), device, descriptor, touch, buttons: 0, failures: 0 })
}

/// One read of a pad's input register, and what it says sent on.
fn read(pad: &mut Pad, input: &mut [u8], pointer_out: Handle) {
    let report = match pad.device.input(input) {
        Ok(report) => {
            pad.failures = 0;
            report
        }
        Err(failure) => {
            pad.failures += 1;
            if pad.failures == FAILURES_MAX {
                println!("[i2chid] {}: {FAILURES_MAX} reads failed in a row (last {failure:?}) - given up on", pad.path);
            }
            return;
        }
    };
    if report.is_empty() {
        return;
    }
    let send = |e: touchpad::Event| {
        let pointer = Pointer { absolute: false, x: e.dx, y: e.dy, buttons: e.buttons, wheel: e.wheel };
        let _ = taaj::send(pointer_out, &pointer.to_message(), &[]);
    };
    if let Some((frames, motion)) = pad.touch.as_mut() {
        if let Some(touches) = report::touchpad(&pad.descriptor, report) {
            if let Some(frame) = frames.feed(&touches) {
                motion.frame(taaj::ticks() * (1000 / abi::TICKS_PER_SECOND), &frame, touches.button, &mut |e| send(e));
            }
            return;
        }
    }
    if let Some((buttons, dx, dy, wheel)) = report::pointer(&pad.descriptor, report) {
        if dx != 0 || dy != 0 || wheel != 0 || buttons != pad.buttons {
            pad.buttons = buttons;
            send(touchpad::Event { buttons, dx, dy, wheel: wheel.clamp(-128, 127) as i8 });
        }
    }
}
