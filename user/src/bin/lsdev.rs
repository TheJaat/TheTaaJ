//! lsdev: the devices the kernel found on the PCI bus and the program
//! driving each (K227), as `lspci -k` says them elsewhere. A program on
//! the disk, given the system's handle to look with.
//!
//!   lsdev        one line each: address, vendor:device, what it is, driver
//!
//! The kernel finds every function and hands each to init, which starts
//! its driver (K75); the kernel knows a function's driver as the program
//! that asks it for the function's BARs, interrupt or DMA memory.
//! Devices behind a controller - a USB stick, a disk on a SATA port -
//! are the controller's driver's business, and are not listed here.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::machine::{class_name, vendor_name, Machine};
use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    if !taaj::arguments().is_empty() {
        eprintln!("usage: lsdev");
        return 2;
    }
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("lsdev: this program was not given the system's handle");
        return 1;
    };
    let machine = match Machine::read(system) {
        Ok(machine) => machine,
        Err(error) => {
            eprintln!("lsdev: the kernel did not say: {:?}", error);
            return 1;
        }
    };
    let all = machine.pci();
    println!("ADDRESS  ID         WHAT                               DRIVER");
    for f in &all {
        let maker = vendor_name(f.vendor);
        let what = if maker.is_empty() { alloc::string::String::from(class_name(f.class, f.subclass, f.interface)) } else { alloc::format!("{maker} {}", class_name(f.class, f.subclass, f.interface)) };
        let driver = f.driver.map_or(alloc::string::String::from("-"), |(name, pid)| alloc::format!("{name} ({pid})"));
        println!("{}  {:04x}:{:04x}  {:<34.34} {}", f.address, f.vendor, f.device, what, driver);
    }
    let driven = all.iter().filter(|f| f.driver.is_some()).count();
    println!("{} PCI functions, {} with a driver running", all.len(), driven);
    0
}
