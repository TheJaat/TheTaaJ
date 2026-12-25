//! pl061 - QEMU virt's GPIO controller, Arm's PL061 (platform-dev-1):
//! the first driver of a device-tree node that is not virtio's, given a
//! platform device (abi::device::PLATFORM) by init for the device
//! table's `dt arm,pl061` row.
//!
//! Startup handles, from init:
//!   0  the device: BAR 0 its registers, WIRED its line - nothing else
//!   1  its description: a DtNodeInfo, then its compatible bytes
//!
//! It checks the device is what the tree says (the PrimeCell ID
//! registers at 0xFE0-0xFFC: part 0x061, designer Arm, cell id
//! 0xB105F00D), that its own handle cannot ask for another platform
//! device (only init's platform handle can), sets every pin as an input
//! interrupting on a rising edge, and says each pin that fires. On QEMU
//! virt pin 3 is the power button (gpio-keys, `system_powerdown` with
//! the machine's ACPI off). Telling power is not done: the PC's button
//! is ACPI's, and AArch64's power is PSCI's (Not done in the journal).

#![no_std]
#![no_main]

extern crate alloc;

use abi::device as op;
use abi::{DtNodeInfo, Error};
use taaj::println;

taaj::program!(main);

const GPIODIR: usize = 0x400;
const GPIOIS: usize = 0x404;
const GPIOIBE: usize = 0x408;
const GPIOIEV: usize = 0x40C;
const GPIOIE: usize = 0x410;
const GPIOMIS: usize = 0x418;
const GPIOIC: usize = 0x41C;
const PERIPH_ID: usize = 0xFE0;
const CELL_ID: usize = 0xFF0;

/// The PL061's peripheral ID (part 0x061, designer 0x41 Arm, any
/// revision) and every PrimeCell's cell ID.
const PART: u32 = 0x061;
const DESIGNER: u32 = 0x41;
const PRIMECELL: u32 = 0xB105_F00D;

struct Pl061(*mut u8);

impl Pl061 {
    fn read(&self, register: usize) -> u32 {
        // SAFETY: `register` is one of the PL061's offsets above, all in
        // its first page, which BAR 0 maps (the kernel rounded the node's
        // range out to whole pages); 32-bit, volatile: a device register.
        unsafe { self.0.add(register).cast::<u32>().read_volatile() }
    }
    fn write(&self, register: usize, value: u32) {
        // SAFETY: as `read`.
        unsafe { self.0.add(register).cast::<u32>().write_volatile(value) }
    }
    /// Four ID registers, a byte each, low first.
    fn id(&self, at: usize) -> u32 {
        (0..4).fold(0, |id, k| id | (self.read(at + 4 * k) & 0xFF) << (8 * k))
    }
}

fn main() -> i64 {
    let (Some(device), Some(described)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[pl061] started without its device");
        return 1;
    };
    let mut message = [0u8; 256];
    let received = match taaj::receive(described, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some((info, _)) = DtNodeInfo::from_bytes(received) else {
        println!("[pl061] no usable description");
        return 2;
    };
    // A driver's handle asks for no other device (platform-dev-1): only
    // init's platform handle does.
    match taaj::device::platform_node(device, info.node) {
        Err(Error::AccessDenied) => println!("[pl061] another platform device asked through its own device handle: refused, as it must be"),
        Ok(_) => println!("[pl061] FAILED: its own device handle gave it another platform device"),
        Err(error) => println!("[pl061] FAILED: its own device handle answered {error:?}, not AccessDenied"),
    }
    let (registers, bar) = match taaj::device::bar(device, 0) {
        Ok(got) => got,
        Err(error) => {
            println!("[pl061] its registers: {error:?}");
            return 2;
        }
    };
    let Ok(mapped) = taaj::memory_map(registers, true) else {
        println!("[pl061] its registers would not map");
        return 2;
    };
    // Where the node's range begins in the page mapped.
    let gpio = Pl061(mapped.wrapping_add((info.registers - bar.base) as usize));
    let (periph, cell) = (gpio.id(PERIPH_ID), gpio.id(CELL_ID));
    if periph & 0xFFF != PART || (periph >> 12) & 0xFF != DESIGNER || cell != PRIMECELL {
        println!("[pl061] FAILED: at {:#x} the ID registers say {periph:#010x}, {cell:#010x} - not a PL061", info.registers);
        return 3;
    }
    println!("[pl061] a PL061 (revision {}) at {:#x}, node {}: PrimeCell {cell:#010x}", periph >> 20 & 0xF, info.registers, info.node);
    // Every pin an input, interrupting on a rising edge; old events gone.
    gpio.write(GPIOIE, 0);
    gpio.write(GPIODIR, 0);
    gpio.write(GPIOIS, 0);
    gpio.write(GPIOIBE, 0);
    gpio.write(GPIOIEV, 0xFF);
    gpio.write(GPIOIC, 0xFF);
    gpio.write(GPIOIE, 0xFF);
    let line = match taaj::device::interrupt(device, op::WIRED) {
        Ok(line) => line,
        Err(error) => {
            println!("[pl061] no line ({error:?}): nothing to wait for");
            loop {
                taaj::sleep(1000 * abi::TICKS_PER_SECOND);
            }
        }
    };
    println!("[pl061] waiting on line {} for its pins", info.interrupt);
    loop {
        if taaj::interrupt_wait(line).is_err() {
            println!("[pl061] its line is gone");
            return 4;
        }
        let fired = gpio.read(GPIOMIS) & 0xFF;
        gpio.write(GPIOIC, fired);
        for pin in (0..8).filter(|pin| fired & 1 << pin != 0) {
            let what = if pin == 3 { " (QEMU virt's power button)" } else { "" };
            println!("[pl061] pin {pin} fired{what}");
        }
    }
}
