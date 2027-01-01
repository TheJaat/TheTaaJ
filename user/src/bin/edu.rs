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
//!      the IOMMU (the kernel says so on the log), the page untouched;
//!   4. a measurement, not a check (k221-rest-1): a mapping and its
//!      close (each timed alone, for 1, 16 and 256 pages: k221-rest-2)
//!      against a copy, for a frame's size and for 64 KiB.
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
    // A page of this machine's (K161): the DMA memory and the program's
    // memory object are both at least that.
    assert!(offset + LENGTH <= taaj::page_size() as usize);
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
    let page = taaj::memory_create(taaj::page_size()).map_err(|_| "no memory")?;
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

    // 4. What a mapping costs against a copy (k221-rest-1), said for the
    // journal's choice: drivers that move small pieces (network frames,
    // sound) copy them through their own DMA memory rather than map the
    // client's memory for each one.
    measure(device);
    Ok(())
}

/// Rounds of each: the copies' mean is said, and the mappings' median
/// and slowest (each round timed alone).
const ROUNDS: u64 = 64;

/// Times DMA_MAP and its close - the mapping made, the unit's cached
/// translations flushed as it goes - each on its own, for memory objects
/// of 1, 16 and 256 pages (k221-rest-2: what grows with the pages and
/// what does not), against copying a full Ethernet frame (1514 bytes)
/// and 64 KiB between two buffers of the program's (a driver's copy goes
/// into its DMA memory, which on the PC is ordinary cached memory: the
/// same cost; edu's own is one page). Said on the log; nothing is
/// checked: the numbers are the machine's (under QEMU, every flush is a
/// trap to it).
fn measure(device: Handle) {
    const FRAME: usize = 1514;
    const BIG: usize = 64 * 1024;
    const SIZES: [u64; 3] = [1, 16, 256];
    // Each size's median map and close, and the slowest of each: under
    // QEMU one round in many waits for the host (another machine's
    // CPUs, its own threads), and a mean says more of those than of
    // the mapping (k221-rest-2: the "~1 ms" of k221-rest-1's sdhci
    // machine).
    let mut maps = [(0u64, 0u64); SIZES.len()];
    let mut slowest = [(0u64, 0u64); SIZES.len()];
    for (n, pages) in SIZES.into_iter().enumerate() {
        // Written first, as step 2's page is: a client's memory has its
        // frames when it is lent.
        let Ok(memory) = taaj::memory_create(pages * 4096) else { return };
        let Ok(mine) = taaj::memory_map(memory, true) else { return };
        // SAFETY: the mapping just made, `pages` pages long.
        unsafe { mine.write_bytes(0x5A, (pages * 4096) as usize) };
        let mut mapping = [0u64; ROUNDS as usize];
        let mut closing = [0u64; ROUNDS as usize];
        for round in 0..ROUNDS as usize {
            let start = taaj::monotonic_ns();
            match taaj::device::dma_map(device, memory, 32) {
                Ok((handle, _)) => {
                    let mapped = taaj::monotonic_ns();
                    let _ = taaj::close(handle);
                    let closed = taaj::monotonic_ns();
                    mapping[round] = mapped - start;
                    closing[round] = closed - mapped;
                }
                Err(error) => {
                    println!("[edu] not measured: dma_map refused {pages} page(s): {error:?}");
                    return;
                }
            }
        }
        mapping.sort_unstable();
        closing.sort_unstable();
        let middle = ROUNDS as usize / 2;
        maps[n] = (mapping[middle], closing[middle]);
        slowest[n] = (mapping[ROUNDS as usize - 1], closing[ROUNDS as usize - 1]);
        let _ = taaj::close(memory);
    }
    // Both written first, so that their frames are there (as a client's
    // message or ring, and a driver's DMA memory, would be).
    let (Ok(source), Ok(target)) = (taaj::memory_create(BIG as u64), taaj::memory_create(BIG as u64)) else { return };
    let (Ok(from), Ok(to)) = (taaj::memory_map(source, true), taaj::memory_map(target, true)) else { return };
    // SAFETY: the two BIG-byte mappings just made, each this program's
    // only view of its memory.
    let (from, to) = unsafe { (core::slice::from_raw_parts_mut(from, BIG), core::slice::from_raw_parts_mut(to, BIG)) };
    to.fill(0);
    from.fill(0xA5);
    let mut copies = [0u64; 2];
    for (n, length) in [FRAME, BIG].into_iter().enumerate() {
        let start = taaj::monotonic_ns();
        for round in 0..ROUNDS {
            from[0] = round as u8;
            to[..length].copy_from_slice(core::hint::black_box(&from[..length]));
            core::hint::black_box(&to[..length]);
        }
        copies[n] = (taaj::monotonic_ns() - start) / ROUNDS;
    }
    println!(
        "[edu] measured (median of {ROUNDS}): DMA_MAP {} ns and its close {} ns for 1 page, {} and {} ns for 16, {} and {} ns for 256; a copy (mean) {} ns for {FRAME} bytes, {} ns for 64 KiB",
        maps[0].0, maps[0].1, maps[1].0, maps[1].1, maps[2].0, maps[2].1, copies[0], copies[1]
    );
    println!(
        "[edu] the slowest of {ROUNDS}: DMA_MAP {} ns and its close {} ns for 1 page, {} and {} ns for 16, {} and {} ns for 256",
        slowest[0].0, slowest[0].1, slowest[1].0, slowest[1].1, slowest[2].0, slowest[2].1
    );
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
    taaj::sleep_forever()
}
