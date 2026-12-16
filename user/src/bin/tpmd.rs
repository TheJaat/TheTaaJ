//! tpmd (tpmd-1, K182): the TPM's driver - a program of its own, as
//! MaK-WSL's 299 asked. It is given the TPM's registers and nothing
//! else: the device init got from the kernel (ACPI's TPM2, the FIFO
//! interface at the PC's 0xFED40000, locality 0's page alone -
//! kernel64::tpm2 refuses any other place), granted as "tpm.device" to
//! this program alone. It serves two names, each with one call - a TPM
//! 2.0 command in, the TPM's response out (tpm2::tis carries it) - and
//! carries only the commands `tpm2::allowed` lets that name's clients
//! send (MaK-WSL's 305):
//!
//! - "tpm": keyd's alone (keyd.service grants it): sealing and
//!   unsealing to PCRs; PCR_Extend of 16 to 23 only.
//! - "tpm.check": what the shell may give a program (tpmcheck): random
//!   bytes, reading PCRs, extending PCR 16.
//!
//! Nothing that clears, takes or locks the TPM is carried for anyone.
//!
//! Startup handles:
//!   0  the TPM's device (its BAR 0: the registers)
//!   1  "tpm"'s requests: each a command, with a channel for the answer
//!   2  "tpm.check"'s requests, the same
//!
//! The answer is the TPM's response (it starts with a tag, 0x80 0x01 or
//! 0x02), or "error: " and why the driver did not carry it - a command
//! not allowed is "error: command not allowed...".
//!
//! At start it tells the TPM to start up (firmware usually has: then the
//! TPM says so, and that is fine), and asks it for 8 random bytes - so
//! the log says the TPM answers before anyone depends on it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use taaj::{println, Handle};
use tpm2::tis::{Registers, Tis, SIZE};
use tpm2::allowed::{allowed, Profile};
use tpm2::{Tpm, Transport};

taaj::program!(main);

/// The TPM's registers, mapped.
struct Mapped(*mut u8);

impl Registers for Mapped {
    fn read8(&mut self, offset: usize) -> u8 {
        // SAFETY: offset < SIZE, inside the mapping of BAR 0 (`start`
        // checked it is SIZE bytes); device memory, read as it is.
        unsafe { self.0.add(offset % SIZE).read_volatile() }
    }
    fn write8(&mut self, offset: usize, value: u8) {
        // SAFETY: as `read8`.
        unsafe { self.0.add(offset % SIZE).write_volatile(value) }
    }
    fn read32(&mut self, offset: usize) -> u32 {
        // SAFETY: as `read8`; every 32-bit register is 4-aligned.
        unsafe { self.0.add(offset % SIZE & !3).cast::<u32>().read_volatile() }
    }
    fn write32(&mut self, offset: usize, value: u32) {
        // SAFETY: as `read32`.
        unsafe { self.0.add(offset % SIZE & !3).cast::<u32>().write_volatile(value) }
    }
    fn now(&mut self) -> u64 {
        taaj::monotonic_ns() / 1_000_000
    }
    fn pause(&mut self) {
        taaj::yield_now();
    }
}

fn start(device: Handle) -> Result<Tis<Mapped>, alloc::string::String> {
    let (registers, bar) = taaj::device::bar(device, 0).map_err(|_| "the device gives no registers (BAR 0)")?;
    if bar.io || bar.size < SIZE as u64 {
        return Err("its BAR 0 is not locality 0's page of the TPM's memory".into());
    }
    let base = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    Tis::new(Mapped(base))
}

fn main() -> i64 {
    let (Some(device), Some(requests), Some(check)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[tpmd] started without its handles");
        return 1;
    };
    let mut tis = match start(device) {
        Ok(tis) => tis,
        Err(why) => {
            println!("[tpmd] {why}");
            return 2;
        }
    };
    let (vendor, id) = tis.vendor_device();
    // Started, and answering: Startup(CLEAR), then 8 random bytes.
    let mut tpm = Tpm::new(tis);
    let checked = tpm.startup().and_then(|()| tpm.random(8));
    let mut tis = tpm.transport;
    match checked {
        Ok(bytes) => println!("[tpmd] a TPM 2.0 (vendor {vendor:#06x}, device {id:#06x}), FIFO interface: it answers ({} random bytes); serving \"tpm\" and \"tpm.check\"", bytes.len()),
        Err(why) => {
            println!("[tpmd] the TPM (vendor {vendor:#06x}) does not answer: {}", why.describe());
            return 2;
        }
    }
    let mut message = Vec::new();
    message.resize(abi::MESSAGE_MAX as usize, 0);
    let mut handles = [0u64; 1];
    let mut served = 0u64;
    let mut refused = 0u64;
    // Turn about, so that neither name's clients keep the other's out.
    let mut first = 0;
    loop {
        let names = [(requests, Profile::Keyring, "tpm"), (check, Profile::Check, "tpm.check")];
        let order = [names[first], names[1 - first]];
        let Ok(ready) = taaj::object_wait(&[order[0].0, order[1].0]) else { return 3 };
        let (channel, profile, name) = order[ready];
        first = 1 - first;
        // Init holds the other ends for good: an error is the end.
        let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return 0 };
        if count != 1 {
            // No channel to answer on: nothing to do with it.
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            continue;
        }
        let answer = handles[0];
        let carried = allowed(profile, &message[..n]).map_err(alloc::string::String::from).and_then(|()| tis.exchange(&message[..n]));
        match carried {
            Ok(response) => {
                let _ = taaj::send(answer, &response, &[]);
                served += 1;
                if served == 1 {
                    println!("[tpmd] the first command served ({} bytes in, {} out)", n, response.len());
                }
            }
            Err(why) => {
                let mut text = Vec::from(&b"error: "[..]);
                text.extend_from_slice(why.as_bytes());
                let _ = taaj::send(answer, &text, &[]);
                if why.starts_with("command not allowed") || why.starts_with("not a TPM command") {
                    refused += 1;
                    // The code is in the log; the command's bytes never.
                    let code = message.get(6..10).map_or(0, |c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
                    if refused <= 8 {
                        println!("[tpmd] refused on \"{name}\": command {code:#x} ({why})");
                    }
                } else {
                    println!("[tpmd] a command not carried: {why}");
                }
            }
        }
        let _ = taaj::close(answer);
    }
}
