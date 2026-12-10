//! edu - a test driver: QEMU's "edu" teaching device, used to check
//! that a device's DMA reaches what it was given and nothing else (K27,
//! the IOMMU; K80, DMA into a program's own memory). Started by init
//! for a 1234:11e8 device (the `devices` table's Kind::Test); only
//! `iommu64-test` has one.
//!
//! The device: a 4 KiB buffer of its own, at 0x40000 in its addresses,
//! and a DMA engine that copies between it and memory - source,
//! destination, count, and a command register whose bit 0 is "go" and
//! clears when the copy is done (100 ms later, QEMU's timer). Bit 1:
//! from the device's buffer to memory, else from memory to it.
//!
//! The checks, each said on the log:
//!   1. its own DMA memory (init's, mapped one to one): a pattern
//!      copied to the device and back, to another place;
//!   2. memory of this program's (K80): a page made here, mapped for the
//!      device (`device::dma_map`), copied to the device and back into
//!      the DMA memory; and the device writing into the page, which this
//!      program then reads;
//!   3. the mapping closed: the device writing there again - refused by
//!      the IOMMU (the kernel says so on the log), the page untouched.
//!
//! Then it waits for ever: a test driver has nothing to serve, and init
//! must not take its end for a crash to restart.

#![no_std]
#![no_main]

use abi::PciDeviceInfo;
use taaj::{println, Handle};

taaj::program!(main);

const SOURCE: usize = 0x80;
const DESTINATION: usize = 0x88;
const COUNT: usize = 0x90;
const COMMAND: usize = 0x98;
const GO: u64 = 1;
const TO_MEMORY: u64 = 2;
/// The device's own buffer, in its addresses.
const BUFFER: u64 = 0x40000;
const LENGTH: usize = 64;

struct Edu {
    registers: *mut u8,
}

impl Edu {
    fn read(&self, at: usize) -> u64 {
        // SAFETY: a register inside the mapped BAR 0 (1 MiB).
        unsafe { self.registers.add(at).cast::<u64>().read_volatile() }
    }

    fn write(&self, at: usize, value: u64) {
        // SAFETY: as `read`.
        unsafe { self.registers.add(at).cast::<u64>().write_volatile(value) }
    }

    /// One copy, waited for: false if it never ended.
    fn copy(&self, from: u64, to: u64, to_memory: bool) -> bool {
        self.write(SOURCE, from);
        self.write(DESTINATION, to);
        self.write(COUNT, LENGTH as u64);
        self.write(COMMAND, GO | if to_memory { TO_MEMORY } else { 0 });
        let deadline = taaj::ticks() + 3 * abi::TICKS_PER_SECOND;
        while self.read(COMMAND) & GO != 0 {
            if taaj::ticks() > deadline {
                return false;
            }
            taaj::sleep(1);
        }
        true
    }
}

fn pattern(seed: u8) -> [u8; LENGTH] {
    core::array::from_fn(|n| (n as u8).wrapping_mul(7) ^ seed)
}

/// LENGTH bytes at `offset` into a mapping of a page or more.
fn bytes(base: *mut u8, offset: usize) -> &'static mut [u8] {
    assert!(offset + LENGTH <= 4096);
    // SAFETY: inside the mapping's first page (checked above), which
    // callers have mapped - the DMA memory, or the program's page.
    unsafe { core::slice::from_raw_parts_mut(base.add(offset), LENGTH) }
}

fn checks(edu: &Edu, info: &PciDeviceInfo, dma: *mut u8, device: Handle) -> Result<(), &'static str> {
    let physical = info.dma_physical;
    // 1. Its own DMA memory, one to one.
    bytes(dma, 0).copy_from_slice(&pattern(1));
    bytes(dma, 0x800).fill(0);
    if !edu.copy(physical, BUFFER, false) || !edu.copy(BUFFER, physical + 0x800, true) {
        return Err("a copy through its own DMA memory never ended");
    }
    if bytes(dma, 0x800) != pattern(1) {
        return Err("its own DMA memory: the pattern did not come back");
    }
    println!("[edu] its own DMA memory: a pattern to the device and back");

    // 2. A page of this program's, mapped for the device (K80): the
    // device's addresses are 32 bits (the test machine's dma_mask).
    let page = taaj::memory_create(4096).map_err(|_| "no memory")?;
    let mine = taaj::memory_map(page, true).map_err(|_| "the page would not map")?;
    bytes(mine, 0).copy_from_slice(&pattern(2));
    let (mapping, at) = match taaj::device::dma_map(device, page, 32) {
        Ok(mapped) => mapped,
        Err(error) => {
            println!("[edu] dma_map refused: {error:?}");
            return Err("the page could not be mapped for the device");
        }
    };
    println!("[edu] a page of its own mapped for the device at {at:#x}");
    bytes(dma, 0x900).fill(0);
    if !edu.copy(at, BUFFER + 0x100, false) || !edu.copy(BUFFER + 0x100, physical + 0x900, true) {
        return Err("a copy from the program's page never ended");
    }
    if bytes(dma, 0x900) != pattern(2) {
        return Err("the device did not read the program's page");
    }
    if !edu.copy(BUFFER, at + 0x80, true) {
        return Err("a copy into the program's page never ended");
    }
    if bytes(mine, 0x80) != pattern(1) {
        return Err("the device did not write the program's page");
    }
    println!("[edu] the device read the program's page and wrote into it");

    // 3. Taken back: the device's write refused, the page untouched.
    taaj::close(mapping).map_err(|_| "the mapping would not close")?;
    bytes(mine, 0x200).fill(0x5A);
    if !edu.copy(BUFFER, at + 0x200, true) {
        return Err("a copy to the unmapped page never ended");
    }
    if bytes(mine, 0x200).iter().any(|&b| b != 0x5A) {
        return Err("the device wrote a page no longer mapped for it");
    }
    println!("[edu] after the mapping closed, the device's write did not land");

    // 4. Read only (abi::device::DMA_READ_ONLY): a page held with READ
    // alone. The device reads it; its write there is refused by the
    // IOMMU - and reported - and the page is untouched.
    let reads = taaj::memory_create(4096).map_err(|_| "no memory")?;
    let theirs = taaj::memory_map(reads, true).map_err(|_| "the page would not map")?;
    bytes(theirs, 0).copy_from_slice(&pattern(3));
    bytes(theirs, 0x300).fill(0xC3);
    let read_right = taaj::duplicate(reads, taaj::rights::READ).map_err(|_| "no read-only handle")?;
    if taaj::device::dma_map(device, read_right, 32).is_ok() {
        return Err("a page held with READ only was mapped for the device to write");
    }
    let (mapping, at) = match taaj::device::dma_map_read_only(device, read_right, 32) {
        Ok(mapped) => mapped,
        Err(error) => {
            println!("[edu] dma_map_read_only refused: {error:?}");
            return Err("the page could not be mapped for the device to read");
        }
    };
    bytes(dma, 0xA00).fill(0);
    if !edu.copy(at, BUFFER + 0x200, false) || !edu.copy(BUFFER + 0x200, physical + 0xA00, true) {
        return Err("a copy from the read-only page never ended");
    }
    if bytes(dma, 0xA00) != pattern(3) {
        return Err("the device did not read the read-only page");
    }
    println!("[edu] a page mapped for the device to read only, at {at:#x}: read");
    if !edu.copy(BUFFER, at + 0x300, true) {
        return Err("a copy into the read-only page never ended");
    }
    if bytes(theirs, 0x300).iter().any(|&b| b != 0xC3) {
        return Err("the device wrote a page mapped for it to read only");
    }
    println!("[edu] the device's write to its read-only page did not land");
    let _ = taaj::close(mapping);
    Ok(())
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(described)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[edu] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let received = match taaj::receive(described, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(received) else {
        println!("[edu] no usable device description");
        return 2;
    };
    // No interrupt: the copies are waited for by looking.
    let (registers, _) = match taaj::device::claim_pci(handle, &mut info, 0, &[], "edu") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[edu] the device's registers: {error:?}");
            return 2;
        }
    };
    let (Ok(registers), Ok(memory)) = (taaj::memory_map(registers, true), taaj::memory_map(dma, true)) else {
        println!("[edu] cannot map the registers or the DMA memory");
        return 2;
    };
    let edu = Edu { registers };
    match checks(&edu, &info, memory, handle) {
        Ok(()) => println!("[edu] all passed"),
        Err(why) => println!("[edu] FAILED: {why}"),
    }
    loop {
        taaj::sleep(1000 * abi::TICKS_PER_SECOND);
    }
}
