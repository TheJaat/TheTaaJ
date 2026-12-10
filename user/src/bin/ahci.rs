//! ahci - the SATA disk driver: a disk on an AHCI controller, from ring 3.
//!
//! The controller is any vendor's - the kernel hands on whatever PCI
//! function says it is one (class 01.06.01) - and so is the disk. What
//! the driver does is in the `ahci` crate, tested there against a
//! simulated controller; this program gives it the controller's real
//! registers, its real DMA memory and a way to wait, and serves what it
//! drives with the same protocol as `blk` (`taaj::block_service::
//! serve_queued`). fs cannot tell the two apart.
//!
//! With NCQ (K9) - when the controller and the disk both do it - up to 8
//! reads and writes are in flight at once, the disk choosing the order;
//! without, one at a time, through the same `begin` and `poll`.
//!
//! Startup handles, from init - the same as blk's:
//!   1  the controller's registers: the memory of its BAR 5, uncached
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo comes first
//!   4  the request channel (abi::block): reads and writes - for fs
//!   5  a second request channel: reads only
//!   6  the controller's interrupt (MSI or MSI-X), if it has one -
//!      else the driver polls
//!
//! On a restart init gives the new driver the same memory and
//! registers. The crate's `Disk::start` stops the port before giving it
//! new lists, which makes it forget whatever the old driver had issued.

#![no_std]
#![no_main]

use abi::{block, PciDeviceInfo};
use ahci::{layout, Dma, Failure, Hba};
use taaj::block_service::{self, Queued, DEPTH_MAX};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The DMA memory must hold the lists, then at least the most one
/// request of the protocol moves.
const DATA_MAX: usize = block::SECTORS_MAX as usize * block::SECTOR;

/// The controller's registers, mapped here, and its interrupt.
struct Registers {
    base: *mut u8,
    size: usize,
    interrupt: Option<Handle>,
}

impl Hba for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is). Volatile:
        // each read is a question to the controller.
        // Little-endian, as every AHCI register is (TheTaaJ K163).
        u32::from_le(unsafe { self.base.add(register).cast::<u32>().read_volatile() })
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: as for `read`.
        unsafe { self.base.add(register).cast::<u32>().write_volatile(value.to_le()) }
    }

    /// With an interrupt: until it fires, or the next tick. The count of
    /// interrupts is the kernel's, so one that fired before the wait is
    /// not lost - the wait returns at once. Polled: give the CPU away.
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
}

struct Sata {
    disk: ahci::Disk<Registers>,
    interrupt: Option<Handle>,
    /// What each slot's command is, for the log if it fails: whether a
    /// write, its first sector, how many.
    flight: [(bool, u64, u32); DEPTH_MAX],
    /// The controller's handle, for DMA_MAP (K80); 0 once the kernel has
    /// said it cannot map (no IOMMU): asked no more.
    lend_to: Handle,
    /// Whether a DMA_MAP has worked: after one has, NotFound means only
    /// that the device's addresses are full for now.
    lent_before: bool,
}

/// A failed command's block status, said in the log.
fn status(what: core::fmt::Arguments, result: Result<(), Failure>) -> u8 {
    match result {
        Ok(()) => block::OK,
        Err(Failure::Disk { status, error, interrupt_status }) => {
            println!("[ahci] {what} failed: status {status:#04x}, error {error:#04x}, port status {interrupt_status:#010x}");
            block::IO_ERROR
        }
        Err(Failure::TimedOut) => {
            println!("[ahci] {what}: no answer");
            block::IO_ERROR
        }
        Err(Failure::Aborted) => {
            println!("[ahci] {what}: aborted by another queued command's failure");
            block::IO_ERROR
        }
    }
}

impl Queued for Sata {
    fn sectors(&self) -> u64 {
        self.disk.identity.sectors
    }

    fn read_only(&self) -> bool {
        false // ATA has no such thing; a disk that refuses says so per write
    }

    fn depth(&self) -> usize {
        self.disk.depth().min(DEPTH_MAX)
    }

    fn slot_data(&mut self, slot: usize, length: usize) -> &mut [u8] {
        let (base, size) = self.disk.slot_data(slot);
        // SAFETY: the slot's data buffer, inside the DMA memory; the
        // service asks only for a slot with nothing in flight, and this
        // borrow ends before the next call.
        unsafe { core::slice::from_raw_parts_mut(base, length.min(size)) }
    }

    fn start(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> u8 {
        self.flight[slot] = (write, sector, count);
        self.disk.begin(slot, write, sector, count);
        block::OK
    }

    /// K80: the client's memory mapped for the HBA through the IOMMU -
    /// read-write for a read, read-only for a write (the HBA only reads
    /// a write's data) - and the slot's one PRD entry pointed at it.
    /// None, and copied as before: no IOMMU, a memory object that cannot
    /// be mapped, or a run one PRD entry cannot say (`ahci::lent_prd`).
    fn start_lent(&mut self, slot: usize, write: bool, sector: u64, count: u32, lent: Handle) -> Option<Result<Handle, u8>> {
        if self.lend_to == 0 {
            return None;
        }
        let bits = if self.disk.addresses_64 { 0 } else { 32 };
        let mapped = if write { taaj::device::dma_map_read_only(self.lend_to, lent, bits) } else { taaj::device::dma_map(self.lend_to, lent, bits) };
        let (mapping, address) = match mapped {
            Ok(mapped) => mapped,
            // No IOMMU, the first time: never asked again.
            Err(Error::NotFound) if !self.lent_before => {
                println!("[ahci] no IOMMU: clients' memory is copied through the DMA memory");
                self.lend_to = 0;
                return None;
            }
            Err(_) => return None,
        };
        if !self.disk.begin_at(slot, write, sector, count, address) {
            let _ = taaj::close(mapping);
            return None;
        }
        if !self.lent_before {
            println!("[ahci] clients' memory mapped for the controller (IOMMU): reads and writes with no copy");
            self.lent_before = true;
        }
        self.flight[slot] = (write, sector, count);
        Some(Ok(mapping))
    }

    fn finished(&mut self) -> Option<(usize, u8)> {
        let (slot, result) = self.disk.poll()?;
        let (write, sector, count) = self.flight[slot];
        let what = if write { "write" } else { "read" };
        Some((slot, status(format_args!("{what} of sector {sector} (+{count})"), result)))
    }

    fn interrupt(&self) -> Option<Handle> {
        self.interrupt
    }

    fn flush(&mut self) -> u8 {
        status(format_args!("flush"), self.disk.flush())
    }

    /// K8: a flush, then STANDBY IMMEDIATE.
    fn shut_down(&mut self) -> u8 {
        let answer = status(format_args!("shutting down"), self.disk.shut_down());
        if answer == block::OK {
            println!("[ahci] shut down: the disk is in standby");
        }
        answer
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[ahci] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Sata, i64> {
    let is_ahci = (info.class, info.subclass, info.interface) == (ahci::CLASS, ahci::SUBCLASS, ahci::INTERFACE);
    // Where the registers begin in the mapping, and whether they all
    // fit in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !is_ahci || !info.registers_in_memory() || !fits || (info.dma_size as usize) < layout::needed(DATA_MAX) {
        println!("[ahci] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the controller's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is. All
    // of it: how much there is decides how many commands may be in
    // flight (the device table gives room for 8).
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    let hba = Registers { base, size, interrupt };
    let disk = ahci::Disk::start(hba, dma, interrupt.is_some()).map_err(|why| {
        println!("[ahci] the controller would not start: {why}");
        5
    })?;
    if disk.sectors_max() < block::SECTORS_MAX {
        println!("[ahci] the disk cannot move {} sectors at once", block::SECTORS_MAX);
        return Err(5);
    }
    let (major, minor, _) = disk.version;
    let sectors = disk.identity.sectors;
    println!(
        "[ahci] AHCI {major}.{minor} controller at {:02x}:{:02x}.{}, {} ports; disk on port {}: {}, {} sectors ({} MiB), {}, {}",
        info.bus,
        info.device,
        info.function,
        disk.ports,
        disk.port(),
        disk.identity.model(),
        sectors,
        sectors / 2048,
        Depth(disk.queued(), disk.depth().min(DEPTH_MAX)),
        match (info.msix, info.msi) {
            (true, _) => "MSI-X interrupts",
            (_, true) => "MSI interrupts",
            _ => "polled",
        }
    );
    Ok(Sata { disk, interrupt, flight: [(false, 0, 0); DEPTH_MAX], lend_to: 0, lent_before: false })
}

/// "8 at once (NCQ)", or "one at a time": what the log says.
struct Depth(bool, usize);

impl core::fmt::Display for Depth {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Depth(true, depth) => write!(f, "{depth} at once (NCQ)"),
            Depth(false, _) => f.write_str("one at a time"),
        }
    }
}

fn main() -> i64 {
    // The device's handle (K75: its registers and interrupt are asked
    // of it), its DMA memory (init's), its description, and requests.
    let (Some(handle), Some(dma), Some(device), Some(writers), Some(readers)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    ) else {
        println!("[ahci] started without its device");
        return 1;
    };

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[ahci] no usable device description");
        return 2;
    };
    // An AHCI controller: its registers in BAR 5 ("ABAR"), MSI-X if it has it, else MSI, else none.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 5, &[abi::device::MSIX, abi::device::MSI], "ahci") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[ahci] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let mut sata = match start(&info, registers, dma, interrupt) {
        Ok(sata) => sata,
        Err(code) => return code,
    };
    sata.lend_to = handle;
    block_service::serve_queued(&mut sata, "ahci", writers, readers)
}
