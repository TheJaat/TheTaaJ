//! gpio - a laptop's GPIO pin controllers (platform-dev-1, K220): the
//! interrupt pins a touchpad on I2C raises, driven with hid::gpio on the
//! platform devices power was granted (abi::device::PLATFORM).
//!
//! Startup handles, from init (gpio.service):
//!   0  gpio.pins: requests from i2chid - "tell me when pin P of
//!      controller C fires" (devices::acpi_pins::WATCH), each with the
//!      channel the news goes on
//!   1  platform.gpio: its devices, asked of power through init
//!      (devices::power::GPIO_PLATFORM_HANDLE)
//!
//! It asks power (abi::power::PLATFORM_DEVICES) which ACPI-only
//! controllers the kernel granted. For each GPIO controller - AMD's FCH
//! (`AMDI0030`) or Intel's PCH of a known layout (`INT344B`) - it maps
//! the registers (BAR 0: whole pages; the ranges' offsets are power's),
//! sets each pin a HID-over-I2C device interrupts on as its `GpioInt`
//! says (hid::gpio's `configure`), and waits on the controller's line.
//! Each pin that fires is acknowledged (`fired`) and told to whoever
//! watches it: one byte, FIRED, on their channel. A level pin stays
//! masked until they answer SERVED (they have read the report) - or
//! until SERVED_PATIENCE passes, so a watcher that died cannot hold the
//! pin off for good.
//!
//! With no GPIO controller granted - every PC without one, QEMU's among
//! them - it says so once and waits, doing nothing.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use devices::acpi_pins::{self, Granted};
use hid::gpio::{self, amd::Amd, intel::Intel};
use taaj::sync::Mutex;
use taaj::{println, Handle};

taaj::program!(main);

/// How long power has to answer: it answers once its AML is loaded.
const ASK_PATIENCE: u64 = 15 * abi::TICKS_PER_SECOND;

/// Where gpio.service puts platform.gpio, its channel to ask power for
/// its devices on (through init).
const PLATFORM: u64 = devices::power::GPIO_PLATFORM_HANDLE;
/// Firings in a row with no pin pending before the line is let go of.
const IDLE_FIRINGS_MAX: u32 = 1000;
/// How long a level pin waits for its watcher's SERVED.
const SERVED_PATIENCE: u64 = abi::TICKS_PER_SECOND / 10;
const _: () = assert!(acpi_pins::AMD_GPIO_SPAN == gpio::amd::SUMMARY_HIGH as u64 + 4);

/// A range of a controller's registers, mapped.
#[derive(Clone, Copy)]
struct Mapped(*mut u8);
// SAFETY: the mapping is the process's; one thread at a time reaches it,
// behind the controller's Mutex.
unsafe impl Send for Mapped {}

impl gpio::Registers for Mapped {
    fn read(&mut self, offset: usize) -> u32 {
        // SAFETY: `offset` is a hid::gpio register inside the range this
        // was made for (power's offset and length, inside BAR 0's pages).
        unsafe { self.0.add(offset).cast::<u32>().read_volatile() }
    }
    fn write(&mut self, offset: usize, value: u32) {
        // SAFETY: as `read`.
        unsafe { self.0.add(offset).cast::<u32>().write_volatile(value) }
    }
}

enum Pins {
    Amd(Amd<Mapped>),
    Intel(Intel<Mapped>),
}

impl Pins {
    fn configure(&mut self, pin: u16, trigger: gpio::Trigger) -> Result<(), gpio::Refused> {
        match self {
            Pins::Amd(c) => c.configure(pin, trigger),
            Pins::Intel(c) => c.configure(pin, trigger),
        }
    }
    fn fired(&mut self, out: &mut dyn FnMut(u16)) {
        match self {
            Pins::Amd(c) => c.fired(out),
            Pins::Intel(c) => c.fired(out),
        }
    }
    fn served(&mut self, pin: u16) {
        match self {
            Pins::Amd(c) => c.served(pin),
            Pins::Intel(c) => c.served(pin),
        }
    }
}

/// Who watches which pin: (controller's path, pin, their channel).
type Watchers = Arc<Mutex<Vec<(String, u16, Handle)>>>;

fn ask_power() -> Vec<(Granted, Handle)> {
    let mut found = Vec::new();
    let Some(watch) = taaj::startup_handle(PLATFORM) else {
        println!("[gpio] no platform.gpio to ask power on");
        return found;
    };
    let Ok((answer, theirs)) = taaj::channel_create() else {
        let _ = taaj::close(watch);
        return found;
    };
    let mut ask = [0u8; 2];
    let n = protocols::power::PlatformDevices { asker: devices::power::PLATFORM_FOR_GPIO }.encode(&mut ask).unwrap_or(0);
    let sent = taaj::send(watch, &ask[..n], &[theirs]);
    let _ = taaj::close(watch);
    if sent.is_err() {
        let _ = taaj::close(answer);
        let _ = taaj::close(theirs);
        return found;
    }
    let deadline = taaj::ticks() + ASK_PATIENCE;
    let mut message = alloc::vec![0u8; 1024];
    let mut handles = [0u64; 1];
    // One message per controller, then the channel closed.
    while let Ok((n, count)) = taaj::receive_until(answer, &mut message, &mut handles, deadline) {
        let granted = protocols::power::PlatformDevice::decode(&message[..n]).and_then(|m| Granted::decode(m.controller));
        match (granted, count) {
            (Some(granted), 1) => found.push((granted, handles[0])),
            (_, 1) => {
                let _ = taaj::close(handles[0]);
            }
            _ => {}
        }
    }
    let _ = taaj::close(answer);
    found
}

/// A GPIO controller started: its pins set, its line waited on by a
/// thread of its own.
fn start(granted: &Granted, device: Handle, watchers: &Watchers) -> Result<(), String> {
    let (registers, bar) = taaj::device::bar(device, 0).map_err(|e| alloc::format!("no registers ({e:?})"))?;
    if !acpi_pins::registers_fit(granted, bar.size) {
        let _ = taaj::close(registers);
        return Err(alloc::format!("its registers as power says are not all in its {:#x} bytes", bar.size));
    }
    let base = taaj::memory_map(registers, true).map_err(|e| alloc::format!("its registers would not map ({e:?})"))?;
    let at = |offset: u32| Mapped(base.wrapping_add(offset as usize));
    let mut pins = match granted.kind {
        acpi_pins::KIND_AMD_GPIO => Pins::Amd(Amd::new(at(granted.ranges.first().ok_or("no range")?.0))),
        acpi_pins::KIND_INTEL_GPIO => {
            let chipset = gpio::intel::chipset(&granted.hid).ok_or("a layout not known here")?;
            let communities = granted.ranges.iter().map(|&(offset, length)| (at(offset), length as usize));
            Pins::Intel(Intel::new(chipset, communities).ok_or("not as many ranges as the chipset has communities, or a community's pads past its range")?)
        }
        _ => return Err("not a GPIO controller".into()),
    };
    for &(pin, trigger) in &granted.pins {
        match pins.configure(pin, trigger) {
            Ok(()) => println!("[gpio] {}: pin {pin:#x} set ({}, {:?})", granted.path, if trigger.level { "level" } else { "edge" }, trigger.polarity),
            Err(why) => println!("[gpio] {}: pin {pin:#x} not set - {}", granted.path, why.describe()),
        }
    }
    let line = taaj::device::interrupt(device, abi::device::WIRED).map_err(|e| alloc::format!("no line ({e:?})"))?;
    let path = granted.path.clone();
    let levels: Vec<u16> = granted.pins.iter().filter(|(_, t)| t.level).map(|&(pin, _)| pin).collect();
    let watchers = Arc::clone(watchers);
    println!("[gpio] {}: {} pin(s) set, waiting on its line", path, granted.pins.len());
    taaj::thread::spawn(move || serve(pins, line, path, levels, watchers)).map_err(|e| alloc::format!("no thread ({e:?})"))?;
    Ok(())
}

/// A controller's thread: each time its line fires, the pins that did,
/// each told to its watchers; a level pin let through again once served.
fn serve(mut pins: Pins, line: Handle, path: String, levels: Vec<u16>, watchers: Watchers) {
    let mut fired = Vec::new();
    let mut idle = 0;
    while taaj::interrupt_wait(line).is_ok() {
        fired.clear();
        pins.fired(&mut |pin| fired.push(pin));
        // A line that keeps firing with no pin of the controller's
        // pending is not this controller's to serve: a wrong trigger in
        // the firmware's table, or (QEMU) nothing behind the line, an
        // active-low level left low. Waited on for ever it would take a
        // CPU; let go of, the pins are not served (Linux's "nobody
        // cared").
        idle = if fired.is_empty() { idle + 1 } else { 0 };
        if idle == IDLE_FIRINGS_MAX {
            println!("[gpio] {path}: its line fired {IDLE_FIRINGS_MAX} times with no pin pending - let go of; its pins are not served");
            let _ = taaj::close(line);
            return;
        }
        for &pin in &fired {
            // Told under the list's lock (a send does not wait): a watcher
            // whose end is closed is taken out and its handle let go there
            // and then, so that no other controller's thread can close the
            // same number once it is a new watcher's.
            let theirs: Vec<Handle> = {
                let mut list = watchers.lock();
                let mut gone = Vec::new();
                for &(ref p, n, channel) in list.iter() {
                    if (*p == path || p == "*") && n == pin && taaj::send(channel, &[acpi_pins::FIRED], &[]) == Err(taaj::Error::PeerClosed) {
                        gone.push(channel);
                    }
                }
                list.retain(|&(_, _, h)| !gone.contains(&h));
                for channel in gone {
                    let _ = taaj::close(channel);
                }
                list.iter().filter(|(p, n, _)| (*p == path || p == "*") && *n == pin).map(|&(_, _, h)| h).collect()
            };
            if levels.contains(&pin) {
                // Masked until served (hid::gpio): the watcher's word, or
                // the patience - never for good.
                let deadline = taaj::ticks() + SERVED_PATIENCE;
                let mut answer = [0u8; 1];
                for channel in &theirs {
                    let _ = taaj::receive_until(*channel, &mut answer, &mut [], deadline);
                }
                pins.served(pin);
            }
        }
    }
    println!("[gpio] {path}: its line is gone");
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[gpio] started without gpio.pins");
        return 1;
    };
    let watchers: Watchers = Arc::new(Mutex::new(Vec::new()));
    let controllers = ask_power();
    let mut started = 0;
    // The controllers driven and the firmware's pins on each: the only
    // pins watched.
    let mut served: Vec<(String, Vec<u16>)> = Vec::new();
    for (granted, device) in &controllers {
        if !matches!(granted.kind, acpi_pins::KIND_AMD_GPIO | acpi_pins::KIND_INTEL_GPIO) {
            let _ = taaj::close(*device);
            continue;
        }
        match start(granted, *device, &watchers) {
            Ok(()) => {
                started += 1;
                served.push((granted.path.clone(), granted.pins.iter().map(|&(pin, _)| pin).collect()));
            }
            Err(why) => println!("[gpio] {} ({}): not started - {why}", granted.path, granted.hid),
        }
    }
    if started == 0 {
        println!("[gpio] power was granted no GPIO controller: nothing to drive");
    }
    // Watch requests, for as long as init keeps the channel - each
    // received whole, however long, so that none stays queued.
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else {
            taaj::sleep_forever()
        };
        match (acpi_pins::watch_of(&message[..n]), count) {
            (Some((pin, path)), 1) => {
                let mut watchers = watchers.lock();
                let served: Vec<(&str, &[u16])> = served.iter().map(|(p, pins)| (p.as_str(), &pins[..])).collect();
                // Watchers whose end is closed out first (an empty message,
                // which a watcher ignores, finds them), under the lock as
                // in `serve`, so that their numbers are let go once.
                let (taken, dead) = acpi_pins::watch_pruned(&served, &mut watchers, |channel| taaj::send(channel, &[], &[]) == Err(taaj::Error::PeerClosed), path, pin);
                for channel in dead {
                    let _ = taaj::close(channel);
                }
                match taken {
                    Ok(()) => {
                        println!("[gpio] pin {pin:#x} of {path} watched");
                        watchers.push((String::from(path), pin, handles[0]));
                    }
                    Err(why) => {
                        println!("[gpio] pin {pin:#x} of {path} not watched - {why}");
                        let _ = taaj::close(handles[0]);
                    }
                }
            }
            (_, count) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
        }
    }
}
