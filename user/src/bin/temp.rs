//! `temp`: the CPU's temperature (K243), as the kernel last read it -
//! each CPU's core, and the package - with TjMax, where the CPU starts
//! slowing itself, and where the kernel warns in the log.
//!
//! Only Intel's digital thermal sensors are read; QEMU's and KVM's CPUs
//! have none, AMD's are elsewhere and AArch64's are the device tree's
//! (not read yet): there it says so.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write;
use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        eprintln!("temp: this program was not given the system");
        return 2;
    };
    let (header, cpus) = match taaj::thermal_info(system) {
        Ok(found) => found,
        Err(error) => {
            eprintln!("temp: the kernel did not say ({error:?})");
            return 1;
        }
    };
    if header[0] == abi::thermal::SENSOR_NONE {
        println!("temp: no temperature sensor this system can read (an emulator's CPU, an AMD CPU before family 10h, or AArch64's)");
        return 0;
    }
    if header[0] == abi::thermal::SENSOR_AMD {
        // m7-power-1 (K243): AMD's sensor is the package's alone.
        let now = if header[2] == 0 { String::from("not read yet") } else { alloc::format!("{} °C", header[2]) };
        println!("temp: package {now} (AMD's sensor); limit {} °C (warned from {} °C)", header[1], header[3]);
        return 0;
    }
    if header[0] == abi::thermal::SENSOR_SCMI {
        // k243-sensors-1 (K243 on ARM): a board's zone, read through SCMI.
        println!("temp: {}", devices::power::temperature_line(&header, &cpus));
        return 0;
    }
    let mut line = String::new();
    if header[2] != 0 {
        let _ = write!(line, "package {} °C; ", header[2]);
    }
    for (cpu, &celsius) in cpus.iter().enumerate() {
        if celsius == 0 {
            let _ = write!(line, "CPU {cpu} -, ");
        } else {
            let _ = write!(line, "CPU {cpu} {celsius} °C, ");
        }
    }
    println!("temp: {}TjMax {} °C (warned from {} °C)", line, header[1], header[3]);
    0
}
