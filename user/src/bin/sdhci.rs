//! sdhci - the SD card reader's driver: a card in an SD host controller,
//! from ring 3 (K220).
//!
//! The controller is any vendor's - the kernel hands on whatever PCI
//! function says it is one (class 08.05) - and so is the card. What the
//! driver does is in the `sdhci` crate, tested there against a simulated
//! controller and card; this program gives it the controller's real
//! registers, its real DMA memory and a way to wait, and serves the card
//! with the same protocol as `blk` (`taaj::block_service::serve`): fs
//! cannot tell an SD card from any other disk.
//!
//! One command at a time: SD has no queue of commands (the A2 cards'
//! command queue is not yet asked for), so `serve`, not `serve_queued`.
//!
//! Startup handles, from init - the same as ahci's:
//!   1  the device's handle: its registers (BAR 0) and interrupt are
//!      asked of it
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo comes first
//!   4  the request channel (abi::block): reads and writes - for fs
//!   5  a second request channel: reads only
//!
//! The first slot only (BAR 0); a card put in after the start is not
//! seen until the driver is restarted.

#![no_std]
#![no_main]

use abi::{block, PciDeviceInfo};
use sdhci::{layout, Controller, Dma, Host, Transfer};
use taaj::block_service::{self, Device};
use taaj::{println, Handle};

taaj::program!(main);

/// The most one request of the protocol moves.
const DATA_MAX: usize = block::SECTORS_MAX as usize * block::SECTOR;

/// The controller's registers, mapped here, and its interrupt.
struct Registers {
    base: *mut u8,
    size: usize,
    interrupt: Option<Handle>,
}

impl Registers {
    fn at<T>(&self, register: usize) -> *mut T {
        let width = core::mem::size_of::<T>();
        assert!(register + width <= self.size && register.is_multiple_of(width), "register {register:#x} is not the controller's");
        // SAFETY: inside the mapping, aligned to its width (checked above).
        unsafe { self.base.add(register).cast::<T>() }
    }
}

// Volatile, each at its own width: each read is a question to the
// controller, each write an order. Little-endian, as every SDHCI
// register is (TheTaaJ K163).
impl Host for Registers {
    fn read8(&mut self, register: usize) -> u8 {
        // SAFETY: `at` checks the place.
        unsafe { self.at::<u8>(register).read_volatile() }
    }
    fn read16(&mut self, register: usize) -> u16 {
        // SAFETY: as above.
        u16::from_le(unsafe { self.at::<u16>(register).read_volatile() })
    }
    fn read32(&mut self, register: usize) -> u32 {
        // SAFETY: as above.
        u32::from_le(unsafe { self.at::<u32>(register).read_volatile() })
    }
    fn write8(&mut self, register: usize, value: u8) {
        // SAFETY: as above.
        unsafe { self.at::<u8>(register).write_volatile(value) }
    }
    fn write16(&mut self, register: usize, value: u16) {
        // SAFETY: as above.
        unsafe { self.at::<u16>(register).write_volatile(value.to_le()) }
    }
    fn write32(&mut self, register: usize, value: u32) {
        // SAFETY: as above.
        unsafe { self.at::<u32>(register).write_volatile(value.to_le()) }
    }

    /// With an interrupt: until it fires, or the next tick. Polled
    /// (QEMU's and many laptops' readers have only the old pin
    /// interrupt, which drivers do not get): give the CPU away.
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

struct Card {
    controller: Controller<Registers>,
    /// K80: the device's handle when clients' memory can be mapped for
    /// it - its DMA sees the CPUs' caches, so their pages need no sync
    /// around the transfer, which this driver could not do for memory it
    /// does not own. None: every transfer is copied through the buffer.
    direct: Option<Handle>,
}

impl Card {
    fn status(&mut self, what: core::fmt::Arguments, result: Result<(), sdhci::Failure>) -> u8 {
        match result {
            Ok(()) => block::OK,
            Err(failure) => {
                println!("[sdhci] {what}: {failure}");
                block::IO_ERROR
            }
        }
    }
}

impl Device for Card {
    fn sectors(&self) -> u64 {
        self.controller.card.blocks
    }

    /// The card's write-protect switch, as it was at the start.
    fn read_only(&self) -> bool {
        self.controller.write_protected
    }

    fn transfer(&mut self, write: bool, sector: u64, count: u32) -> u8 {
        let result = if write { self.controller.write(sector, count) } else { self.controller.read(sector, count) };
        let what = if write { "write" } else { "read" };
        self.status(format_args!("{what} of sector {sector} (+{count})"), result)
    }

    fn data(&mut self, length: usize) -> &mut [u8] {
        let (base, size) = self.controller.data();
        // SAFETY: the data buffer, inside the DMA memory; the service
        // asks for it only between transfers, and this borrow ends before
        // the next call.
        unsafe { core::slice::from_raw_parts_mut(base, length.min(size)) }
    }

    fn direct(&self) -> Option<Handle> {
        self.direct
    }

    /// ADMA2 told the client's mapped memory instead of the data buffer;
    /// None (copied through the buffer) where it cannot be - a controller
    /// without ADMA2, or an address its 32-bit table cannot say
    /// (`sdhci::adma_reaches`).
    fn transfer_at(&mut self, write: bool, sector: u64, count: u32, at: u64) -> Option<u8> {
        let result = self.controller.transfer_at(write, sector, count, at)?;
        let what = if write { "write" } else { "read" };
        Some(self.status(format_args!("{what} of sector {sector} (+{count}) at a client's memory"), result))
    }

    /// No cache to empty: the last write is on the card when the card
    /// stops being busy (the crate's `flush`).
    fn flush(&mut self) -> u8 {
        let result = self.controller.flush();
        self.status(format_args!("flush"), result)
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[sdhci] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Card, i64> {
    let is_sdhci = (info.class, info.subclass) == (sdhci::CLASS, sdhci::SUBCLASS);
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !is_sdhci || !info.registers_in_memory() || !fits || size < 0x100 || (info.dma_size as usize) < layout::needed(DATA_MAX) {
        println!("[sdhci] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the controller's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for nothing
    // else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, layout::needed(DATA_MAX)) };
    let host = Registers { base, size, interrupt };
    let controller = Controller::start(host, dma, interrupt.is_some()).map_err(|why| {
        println!("[sdhci] the card would not start: {why}");
        5
    })?;
    let card = controller.card;
    let (name, length) = card.name();
    // An eMMC (devices-sd-2): its EXT_CSD's revision; only its user
    // area is used.
    struct Kind(sdhci::Card);
    impl core::fmt::Display for Kind {
        fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
            match (self.0.mmc, self.0.ext_csd_rev) {
                (false, _) => f.write_str(if self.0.version2 { "SD 2.0+" } else { "SD 1.x" }),
                (true, 0) => f.write_str("MMC before 4.0"),
                (true, rev) => write!(f, "eMMC (EXT_CSD revision {rev}), user area"),
            }
        }
    }
    let kind = Kind(card);
    println!(
        "[sdhci] SD host controller {}.00 at {:02x}:{:02x}.{}: card {} (maker {:#04x}), {}, {} sectors ({} MiB), {} kHz, {} line{}, {}{}",
        controller.version + 1,
        info.bus,
        info.device,
        info.function,
        core::str::from_utf8(&name[..length]).unwrap_or("?"),
        card.maker(),
        kind,
        card.blocks,
        card.blocks / 2048,
        controller.clock_khz,
        card.lines,
        if card.lines == 1 { "" } else { "s" },
        match controller.transfer {
            Transfer::Adma => "ADMA2",
            Transfer::Pio => "PIO",
        },
        if controller.write_protected { ", write-protected" } else { "" },
    );
    Ok(Card { controller, direct: None })
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(device), Some(writers), Some(readers)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    ) else {
        println!("[sdhci] started without its device");
        return 1;
    };

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[sdhci] no usable device description");
        return 2;
    };
    // The first slot's registers in BAR 0; MSI-X or MSI if it has them.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSIX, abi::device::MSI], "sdhci") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[sdhci] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let mut card = match start(&info, registers, dma, interrupt) {
        Ok(card) => card,
        Err(code) => return code,
    };
    card.direct = taaj::device::coherent(handle).then_some(handle);
    block_service::serve(&mut card, "sdhci", writers, readers)
}
