//! i219 - the driver of Intel's I219, the Ethernet of most Intel laptops
//! and desktops since Skylake (K5): the MAC in the chipset (the PCH),
//! its PHY on a bus of its own, both shared with the Management Engine.
//!
//! The start is the `e1000` crate's `pch` module, in Linux v6.12's
//! e1000e order and tested there against a simulated I219: the NVM read
//! and checked (never written), the semaphore taken with a bounded wait
//! (never forced), the PHY out of ULP and reset, the MAC reset, the
//! address from RAR 0 (refused if invalid), the hardware set up. Then
//! the same rings as `e1000`'s, and the same service: `taaj::nic_service`,
//! abi::nic - the network stack cannot tell the three card drivers apart.
//!
//! Startup handles, from init - the same as e1000's (card.service):
//!   0  the device (K75: its registers, interrupt and configuration
//!      space are asked of it)
//!   1  its DMA memory: physically contiguous, its address known
//!   2  the device channel: the PciDeviceInfo comes first
//!   3  the request channel (abi::nic)
//!
//! Every refusal says which rule refused, and leaves the NVM as it was:
//! a refused card is to be reported, not worked around.

#![no_std]
#![no_main]

use abi::{nic, PciDeviceInfo};
use e1000::pch::{self, DmaRings, Pch};
use e1000::{layout, Bus, Dma};
use taaj::nic_service::{self, Address};
use taaj::{println, Handle};

taaj::program!(main);

/// The last registers the start uses are the flash's, in BAR 0 above
/// the MAC's (pch::reg::FLASH): the registers given must reach past them.
const REGISTERS_NEEDED: usize = pch::reg::FDATA0 + 4;

/// The card's registers, mapped here.
struct Registers {
    base: *mut u8,
    size: usize,
}

impl Bus for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the card's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is; the flash
        // too, which takes only 32-bit accesses). Volatile: each read is
        // a question to the card - and reading ICR clears it.
        // Little-endian, as every register of the family is.
        u32::from_le(unsafe { self.base.add(register).cast::<u32>().read_volatile() })
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register + 4 <= self.size, "register {register:#x} is past the card's");
        // SAFETY: as for `read`.
        unsafe { self.base.add(register).cast::<u32>().write_volatile(value.to_le()) }
    }

    fn pause(&mut self) {
        taaj::sleep(1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// The card, running.
struct Intel(e1000::Card<Registers>);

impl nic_service::Card for Intel {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.0.address
    }

    fn link_up(&mut self) -> bool {
        self.0.link_up()
    }

    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.0.receive(&mut |frame: Option<&[u8]>, checked: bool| pass(frame, checked));
    }

    /// Checksums both ways; not segments. Linux turns TSO off on an
    /// I219 at 10 and 100 Mb/s ("to avoid some hardware issues"), and
    /// on the SPT always ("transfer speed being capped at 60%"); what
    /// a driver offers here is fixed for its life, so: never.
    fn offloads(&self) -> u8 {
        nic::OFFLOAD_CHECKSUM | nic::OFFLOAD_CHECKED
    }

    fn send_hinted(&mut self, frame: &[u8], hint: nic::Hint) -> bool {
        // No segment size: segments are not offered, and a hint for one
        // is not passed on.
        let offload = e1000::Offload { checksum_start: usize::from(hint.checksum_start), checksum_offset: usize::from(hint.checksum_offset), segment: 0 };
        self.0.send_offloaded(frame, offload)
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

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[i219] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, device: Handle, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Intel, i64> {
    let Some((model, family)) = pch::i219(info.vendor_id, info.device_id) else {
        println!("[i219] {:04x}:{:04x} is not an I219", info.vendor_id, info.device_id);
        return Err(2);
    };
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !info.registers_in_memory() || !fits || size < REGISTERS_NEEDED || (info.dma_size as usize) < layout::NEEDED {
        println!("[i219] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the card's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let mut dma = unsafe { Dma::new(memory, info.dma_physical, layout::NEEDED) };
    let mut bus = Registers { base, size };
    let where_ = (info.bus, info.device, info.function);
    // The rings' hang state is PCI configuration word 0xE4; a word that
    // cannot be read says "not hung" (the flush is for a running card).
    let hang_state = || taaj::device::config_read(device, u64::from(pch::mac::PCICFG_DESC_RING_STATUS), 2).map_or(0, |word| word as u16);
    let (address, notes) = match pch::start(&mut bus, family, &mut DmaRings { dma: &mut dma, hang_state }) {
        Ok(started) => started,
        Err(why) => {
            println!("[i219] Intel {model} at {:02x}:{:02x}.{}: {why}", where_.0, where_.1, where_.2);
            return Err(5);
        }
    };
    // What Linux only warns about, said the same way.
    if notes.ulp_failed {
        println!("[i219] the PHY did not leave ULP as asked (Linux: \"Failed to disable ULP\"); started anyway");
    }
    if notes.ulp_slow {
        println!("[i219] the ME took over a second to finish ULP (Linux: \"a firmware bug\")");
    }
    if notes.reset_blocked {
        println!("[i219] the ME blocked a PHY reset (Linux: \"Reset blocked by ME\"); not reset");
    }
    let mut card = pch::rings(bus, dma, address).map_err(|why| {
        println!("[i219] the rings: {why}");
        5
    })?;
    if interrupt.is_some() {
        card.enable_interrupts();
    }
    let family = match family {
        Pch::Spt => "SPT",
        Pch::Cnp => "CNP",
        Pch::Tgp => "TGP",
        Pch::Adp => "ADP",
        Pch::Mtp => "MTP",
    };
    println!(
        "[i219] Intel {model} ({family}) at {:02x}:{:02x}.{}: address {}, PHY {:#010x}, link {}, rings of {} and {}, {}",
        where_.0,
        where_.1,
        where_.2,
        Address(card.address),
        notes.phy_id,
        if card.link_up() { "up" } else { "down" },
        e1000::RX_DESCRIPTORS,
        e1000::TX_DESCRIPTORS,
        if interrupt.is_some() { "MSI interrupts" } else { "polled" }
    );
    Ok(Intel(card))
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(device), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[i219] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[i219] no usable device description");
        return 2;
    };
    // Its registers in BAR 0 (the MAC's, then the flash's); MSI, or
    // polled. Not MSI-X: the I219 has none.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSI], "i219") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[i219] the card's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let mut card = match start(&info, handle, registers, dma, interrupt) {
        Ok(card) => card,
        Err(code) => return code,
    };
    nic_service::serve(&mut card, "i219", requests, interrupt)
}
