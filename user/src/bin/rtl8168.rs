//! rtl8168 - Realtek's RTL8111/8168 gigabit Ethernet card's driver (K6):
//! the 8168B and 8168C/CP revisions; the others are refused, by their XID.
//!
//! What the driver does with the card is in the `rtl8168` crate, tested
//! there against a simulated card (QEMU has no model of it); this program
//! gives it the card's real registers and DMA memory, and serves it with
//! the same protocol as `nic` and `e1000` (`taaj::nic_service`). Nothing
//! here has run on hardware yet (rtl8168-1's journal).
//!
//! Startup handles, from init - the same as e1000's:
//!   0  the device: its registers (BAR 2, memory) and interrupt asked of it
//!   1  init's DMA memory for it: physically contiguous, its address known
//!   2  the device channel: the PciDeviceInfo comes first
//!   3  the request channel (abi::nic)
//!
//! **DMA.** The rings and buffers are this program's own memory, mapped
//! for the card through the IOMMU (`device::dma_map`): the card reaches
//! those pages and nothing else. A machine without an IOMMU cannot do
//! that, and refusing would leave most PCs without a network: there, as
//! e1000 does, the card is given init's DMA memory, and the log says
//! once that the card can reach all memory.

#![no_std]
#![no_main]

use abi::{nic, PciDeviceInfo};
use rtl8168::{layout, reg, Bus, Dma};
use taaj::nic_service::{self, Address};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// The memory BAR: BAR 2 on the 8168s driven (BAR 0 is the same
/// registers as I/O ports). Linux takes the first memory BAR; on these
/// it is this one.
const REGISTERS_BAR: u64 = 2;

/// The last register the driver uses: the registers given must reach
/// past it.
const REGISTERS_NEEDED: usize = reg::LAST + 4;

/// The card's addresses for its DMA memory: 32 bits. Linux gives 64
/// only from the 8168CP's later revisions on (its RTL_GIGA_MAC_VER_18);
/// 32 suits every revision driven.
const DMA_BITS: u64 = 32;

/// The card's registers, mapped here.
struct Registers {
    base: *mut u8,
    size: usize,
}

impl Registers {
    fn at(&self, register: usize, width: usize) -> *mut u8 {
        assert!(register + width <= self.size && register % width == 0, "register {register:#x} is past the card's, or unaligned");
        // SAFETY: inside the mapping (checked above).
        unsafe { self.base.add(register) }
    }
}

// Volatile: each read is a question to the card, each write an order.
// Little-endian, as every RTL8168 register is.
impl Bus for Registers {
    fn read8(&mut self, register: usize) -> u8 {
        // SAFETY: `at` checked it is inside the mapping.
        unsafe { self.at(register, 1).read_volatile() }
    }
    fn read16(&mut self, register: usize) -> u16 {
        // SAFETY: as read8, and aligned (checked by `at`).
        u16::from_le(unsafe { self.at(register, 2).cast::<u16>().read_volatile() })
    }
    fn read32(&mut self, register: usize) -> u32 {
        // SAFETY: as read16.
        u32::from_le(unsafe { self.at(register, 4).cast::<u32>().read_volatile() })
    }
    fn write8(&mut self, register: usize, value: u8) {
        // SAFETY: as read8.
        unsafe { self.at(register, 1).write_volatile(value) }
    }
    fn write16(&mut self, register: usize, value: u16) {
        // SAFETY: as read16.
        unsafe { self.at(register, 2).cast::<u16>().write_volatile(value.to_le()) }
    }
    fn write32(&mut self, register: usize, value: u32) {
        // SAFETY: as read16.
        unsafe { self.at(register, 4).cast::<u32>().write_volatile(value.to_le()) }
    }
    fn pause(&mut self) {
        taaj::sleep(1);
    }
    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

struct Realtek(rtl8168::Card<Registers>);

impl nic_service::Card for Realtek {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.0.address
    }

    fn link_up(&mut self) -> bool {
        self.0.link_up()
    }

    /// No checksum offload asked of the card yet: every frame unchecked.
    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.0.receive(|frame| pass(frame, false));
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        self.0.send(frame)
    }

    fn take_sent(&mut self) {
        self.0.take_sent();
    }

    fn set_groups(&mut self, groups: &[[u8; nic::ADDRESS]]) {
        self.0.set_groups(groups);
    }

    fn transmit_full(&mut self) -> bool {
        self.0.transmit_full()
    }

    fn interrupt_seen(&mut self) {
        let _ = self.0.interrupt_seen();
    }
}

/// The DMA memory the card is given: this program's own, mapped for it
/// through the IOMMU - or, without one, init's (the fallback). Kept for
/// as long as the driver runs: closing the mapping would take the pages
/// back from the card.
struct Memory {
    base: *mut u8,
    device: u64,
    /// Through the IOMMU: the mapping's handle.
    _mapping: Option<Handle>,
}

fn own_memory(device: Handle) -> Result<Memory, Error> {
    let memory = taaj::memory_create(layout::NEEDED as u64)?;
    let base = taaj::memory_map(memory, true)?;
    let (mapping, at) = taaj::device::dma_map(device, memory, DMA_BITS)?;
    Ok(Memory { base, device: at, _mapping: Some(mapping) })
}

fn memory(device: Handle, info: &PciDeviceInfo, dma: Handle) -> Result<Memory, i64> {
    match own_memory(device) {
        Ok(memory) => {
            println!("[rtl8168] the card's memory is its own, through the IOMMU at {:#x}", memory.device);
            Ok(memory)
        }
        // No IOMMU: init's memory, as e1000 has. Said once per start.
        Err(Error::NotFound) => {
            if (info.dma_size as usize) < layout::NEEDED || info.dma_physical + layout::NEEDED as u64 > 1 << DMA_BITS {
                println!("[rtl8168] no usable DMA memory");
                return Err(2);
            }
            let base = taaj::memory_map(dma, true).map_err(|error| {
                println!("[rtl8168] cannot map the DMA memory: {error:?}");
                4
            })?;
            if taaj::device::coherent(device) {
                println!("[rtl8168] no IOMMU: the card can reach all memory");
            }
            Ok(Memory { base, device: info.dma_physical, _mapping: None })
        }
        Err(error) => {
            println!("[rtl8168] the card's memory could not be mapped for it: {error:?}");
            Err(4)
        }
    }
}

fn start(device: Handle, info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<(Realtek, Memory), i64> {
    // Where the registers begin in the mapping, and whether they all fit
    // in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !rtl8168::is_rtl8168(info.vendor_id, info.device_id) || !info.registers_in_memory() || !fits || size < REGISTERS_NEEDED {
        println!("[rtl8168] no usable device description (memory registers in BAR {REGISTERS_BAR})");
        return Err(2);
    }
    // On a bridge whose devices do not see the CPUs' caches (K206) the
    // card is driven as e1000 is: the kernel maps the DMA memory init
    // hands over uncached, and refuses to map this program's own memory
    // for the card (`own_memory` gets NotFound, k206-1) - so the rings
    // are never in cached memory. Said, since it is slower.
    if !taaj::device::coherent(device) {
        println!("[rtl8168] the card's DMA does not see the CPUs' caches here: its rings in init's uncached DMA memory");
    }
    let page = taaj::memory_map(registers, true).map_err(|error| {
        println!("[rtl8168] cannot map the card's registers: {error:?}");
        4
    })?;
    let memory = memory(device, info, dma)?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: NEEDED bytes at `memory.base`, mapped writable here and
    // used for nothing else; `memory.device` is where they are for the
    // card, one unbroken range (the IOMMU's mapping, or init's
    // contiguous memory).
    let ring = unsafe { Dma::new(memory.base, memory.device, layout::NEEDED) };
    let mut card = rtl8168::Card::start(Registers { base, size }, ring).map_err(|why| {
        // Names the XID (K6's condition): which revision, and why not.
        println!("[rtl8168] {:02x}:{:02x}.{}: {why}", info.bus, info.device, info.function);
        5
    })?;
    if interrupt.is_some() {
        card.enable_interrupts();
    }
    let link = if card.link_up() { "up" } else { "down" };
    println!(
        "[rtl8168] Realtek {} (XID {:#05x}) at {:02x}:{:02x}.{}: address {}, link {}, rings of {} and {}, {}",
        card.name,
        card.xid,
        info.bus,
        info.device,
        info.function,
        Address(card.address),
        link,
        rtl8168::RX_DESCRIPTORS,
        rtl8168::TX_DESCRIPTORS,
        if interrupt.is_some() { "MSI interrupts" } else { "polled" }
    );
    Ok((Realtek(card), memory))
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(device), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[rtl8168] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[rtl8168] no usable device description");
        return 2;
    };
    // MSI, or polled. Not MSI-X (the 8168E on have it): one vector is
    // all this driver uses.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, REGISTERS_BAR, &[abi::device::MSI], "rtl8168") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[rtl8168] the card's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let (mut card, _memory) = match start(handle, &info, registers, dma, interrupt) {
        Ok(started) => started,
        Err(code) => return code,
    };
    nic_service::serve(&mut card, "rtl8168", requests, interrupt)
}
