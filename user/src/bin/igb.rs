//! igb - the driver of Intel's igb family of gigabit cards (igb-1, K308):
//! the 82576 QEMU gives with `-device igb`, and - listed, driven once
//! each has been seen working - the 82580, I350, I210 and I211 of many
//! server and desktop boards (docs/design/igb.md).
//!
//! What the driver does with the card is in the `igb` crate, tested
//! there against a simulated 82576 and against cards that lie; this
//! program gives it the card's real registers and DMA memory, and
//! serves it with the same protocol as `nic` and `e1000`
//! (`taaj::nic_service`). The network stack cannot tell them apart.
//!
//! Startup handles, from init - the same as e1000's (card.service):
//!   0  the device (K75: its registers, interrupt and configuration
//!      space are asked of it)
//!   1  its DMA memory: physically contiguous, its address known
//!   2  the device channel: the PciDeviceInfo comes first
//!   3  the request channel (abi::nic)
//!
//! Interrupts: MSI-X (receive, transmit and the rest on entries of
//! their own, as many as the kernel gives), else MSI, else the card's
//! pin (K14), else polled. On a restart init gives the new driver the
//! same memory and registers; the crate's `Card::start` resets the
//! card, which forgets the old driver's rings.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{nic, PciDeviceInfo};
use igb::{layout, reg, Bus, Dma, Interrupts};
use taaj::nic_service::{self, Address};
use taaj::{println, Handle};

taaj::program!(main);

/// The card's registers, mapped here.
struct Registers {
    base: *mut u8,
    size: usize,
}

impl Bus for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the card's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is). Volatile:
        // each read is a question to the card - and reading ICR clears it.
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

/// The card, its device handle (for its power state), and when the PHY
/// was last asked for the link line (`say_link`).
struct Intel(igb::Card<Registers>, Handle, Option<u64>);

/// At most one look at the PHY a second for the link line: a card whose
/// link flaps on every interrupt must not stop the service for the
/// PHY's reads each time (the code review's round 1).
const PHY_LOOK_EVERY: u64 = 100;

impl Intel {
    /// Says the link's change, if it changed since the last look: up,
    /// with what the PHY negotiated, or down. The PHY's word, not
    /// STATUS's speed bits: QEMU's card never sets those (it would say
    /// 10 Mb/s half duplex at every link). STATUS's only if the PHY
    /// cannot be asked - one try for its semaphore, since this runs
    /// while serving.
    fn say_link(&mut self) {
        let Some(link) = self.0.link_changed() else { return };
        if !link.up {
            println!("[igb] link down");
            return;
        }
        let now = taaj::ticks();
        if self.2.is_some_and(|then| now.saturating_sub(then) < PHY_LOOK_EVERY) {
            println!("[igb] link up (the PHY not asked: it was asked less than a second ago)");
            return;
        }
        self.2 = Some(now);
        match self.0.negotiation() {
            Ok(negotiation) => println!("[igb] link up ({negotiation})"),
            Err(error) => println!("[igb] link up (STATUS: {} Mb/s {} duplex; the PHY did not say: {error:?})", link.speed, if link.full { "full" } else { "half" }),
        }
    }
}

impl nic_service::Card for Intel {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.0.address
    }

    /// Read when asked (net's INFO): STATUS says it now. A change is
    /// said here too, for a card without interrupts.
    fn link_up(&mut self) -> bool {
        self.say_link();
        self.0.link().up
    }

    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.0.receive(|frame: Option<&[u8]>, checked: bool| pass(frame, checked));
    }

    /// Checksums both ways; not segments (TSO is not done yet).
    fn offloads(&self) -> u8 {
        nic::OFFLOAD_CHECKSUM | nic::OFFLOAD_CHECKED
    }

    /// The card finishes the sum when its context can say where; else
    /// (a short frame, an offset it has no type for) it is finished here.
    /// A segment is refused: segments are not offered.
    fn send_hinted(&mut self, frame: &[u8], hint: nic::Hint) -> bool {
        if hint.segment != 0 || frame.len() > nic::FRAME_MAX {
            return false;
        }
        match self.0.send_checksummed(frame, usize::from(hint.checksum_start), usize::from(hint.checksum_offset)) {
            Some(sent) => sent,
            None => {
                let mut copy = [0u8; nic::FRAME_MAX];
                let copy = &mut copy[..frame.len()];
                copy.copy_from_slice(frame);
                hint.finish(copy) && self.0.send(copy)
            }
        }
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

    /// The card interrupts for every frame it sends (TXDW, or the
    /// transmit vector), so when it is full the next interrupt is the one
    /// that says it has room.
    fn transmit_full(&mut self) -> bool {
        self.0.transmit_full()
    }

    /// The frames of the batch told to the card at once: one TDT write.
    fn kick(&mut self) {
        self.0.kick();
    }

    /// One line for everything (MSI, a pin): ICR read - the answer -
    /// and a link change said.
    fn interrupt_seen(&mut self) {
        if self.0.interrupt_seen() & reg::INT_LSC != 0 {
            self.say_link();
        }
    }

    /// Line n is MSI-X entry n. A queue's own entry: its causes cleared
    /// themselves, ICR not read; the entry with the rest (the link): as
    /// `interrupt_seen`.
    fn interrupt_seen_on(&mut self, line: usize) {
        if self.0.queue_only(line) {
            self.0.queue_interrupt_seen();
        } else {
            self.interrupt_seen();
        }
    }

    /// Asked once the ring has been full for GONE_WRONG_AFTER: a card
    /// whose link is up and which has given back no sent frame (DD)
    /// since the last ask has stopped sending. init starts the driver
    /// afresh, which resets it. A link that is down is not a card gone
    /// wrong.
    fn gone_wrong(&mut self) -> Option<&'static str> {
        self.0.stalled().then_some("its link is up, and it has given back no sent frame since it was last asked")
    }

    /// K83: put to sleep when the driver ends - stopped (`service stop`,
    /// shutdown) or with no clients left - as e1000 does.
    fn sleeps_at_end(&self) -> bool {
        true
    }

    /// Quiet (the firmware told no driver has it), then D3hot. A card
    /// with no power management stays in D0, quiet; the next driver puts
    /// it back in D0 at its start (`awake`).
    fn sleep(&mut self) -> alloc::string::String {
        self.0.quiesce();
        match taaj::device::power(self.1, abi::device::D3HOT) {
            Ok(_) => alloc::string::String::from("the card quiet, in D3hot"),
            Err(error) => alloc::format!("the card quiet; it has no power state to go to ({error:?}) - left in D0"),
        }
    }
}

/// K83: the card in D0 before it is set up - a driver before this one
/// (`sleep`) or the firmware may have left it in D3hot, where its
/// registers do not answer. Before its BAR and interrupt are claimed,
/// since the kernel puts back the configuration it had going to sleep.
fn awake(handle: Handle) {
    match taaj::device::power(handle, abi::device::D0) {
        Ok(abi::device::D3HOT) => println!("[igb] the card was in D3hot - back in D0 (K83)"),
        Ok(before) if before != abi::device::D0 => println!("[igb] the card was in D{before} - back in D0 (K83)"),
        _ => {}
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[igb] cannot map {what}: {error:?}");
        4
    })
}

/// The MSI-X vectors for receive, transmit and the rest, by how many
/// lines the kernel gave (e1000's K79 rule): each its own; receive and
/// the rest sharing the first; or all on one.
fn vectors(lines: usize) -> (u8, u8, u8) {
    match lines {
        3.. => (0, 1, 2),
        2 => (0, 1, 0),
        _ => (0, 0, 0),
    }
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, lines: &[Handle]) -> Result<igb::Card<Registers>, i64> {
    let Some(model) = igb::driven(info.vendor_id, info.device_id) else {
        println!("[igb] {:04x}:{:04x} is not a card this driver drives", info.vendor_id, info.device_id);
        return Err(2);
    };
    // Where the registers begin in the mapping, and whether they all fit
    // in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !info.registers_in_memory() || !fits || size < reg::NEEDED || (info.dma_size as usize) < layout::NEEDED {
        println!("[igb] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the card's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, layout::NEEDED) };
    let at = alloc::format!("{:02x}:{:02x}.{}", info.bus, info.device, info.function);
    let mut card = igb::Card::start(Registers { base, size }, dma, model.mac).map_err(|why| {
        println!("[igb] Intel {} at {at}: {why}", model.name);
        5
    })?;
    let interrupts = match (lines.len(), info.msix) {
        (0, _) => Interrupts::Polled,
        (n, true) => {
            let (receive, transmit, other) = vectors(n);
            Interrupts::Msix { receive, transmit, other }
        }
        (_, false) => Interrupts::Single,
    };
    card.enable_interrupts(interrupts, igb::THROTTLE_DEFAULT);
    // Autonegotiation began in `start`; its link waited for, at most
    // LINK_WAIT - a cable pulled out is not an error.
    let up = card.wait_for_link(igb::LINK_WAIT);
    let from = card.address_from;
    let nvm = match (from.nvm, from.written) {
        _ if from.alternate => "the 82576's alternate one (NVM word 0x37; written to RAR 0, as Linux)",
        (_, true) => "from its NVM (RAR 0 had none: written there)",
        (Some(address), false) if address == card.address => "its NVM agrees",
        (Some(_), false) => "its NVM says another (RAR 0's taken, as Linux)",
        (None, false) => "its NVM has none",
    };
    println!(
        "[igb] Intel {} at {at}: address {}, link {}, rings of {} and {}, {}; the address: {}{nvm}",
        model.name,
        Address(card.address),
        if up { "up" } else { "down" },
        igb::RX_DESCRIPTORS,
        igb::TX_DESCRIPTORS,
        match interrupts {
            Interrupts::Polled => "polled",
            Interrupts::Single if info.msi => "MSI interrupts",
            Interrupts::Single => "its pin's interrupts",
            Interrupts::Msix { .. } if lines.len() == 1 => "MSI-X interrupts, one entry for everything",
            Interrupts::Msix { .. } => "MSI-X interrupts",
        },
        if from.invm { "iNVM, " } else { "" }
    );
    if let Interrupts::Msix { receive, transmit, other } = interrupts {
        if lines.len() > 1 {
            println!("[igb] MSI-X: receive on entry {receive}, transmit on entry {transmit}, the link and the rest on entry {other}; at most {} interrupts a second each (EITR {})", igb::THROTTLE_DEFAULT, igb::throttle_interval(igb::THROTTLE_DEFAULT));
        }
    }
    if !card.phy_reset {
        println!("[igb] the firmware blocks PHY resets (MANC): the PHY not reset");
    }
    Ok(card)
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(device), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[igb] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[igb] no usable device description");
        return 2;
    };
    // Woken first (K83): out of D3hot the kernel writes back the
    // configuration the card had, which would undo an interrupt set up
    // before it.
    awake(handle);
    let kinds = [abi::device::MSIX, abi::device::MSI, abi::device::WIRED];
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &kinds, "igb") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[igb] the card's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let mut lines = [0 as Handle; nic_service::LINES_MAX];
    let mut count = 0;
    if let Some(first) = interrupt {
        lines[0] = first;
        count = 1;
        if info.msix {
            // Entries 1 and 2, while the kernel has them; fewer, shared.
            while count < nic_service::LINES_MAX {
                match taaj::device::interrupt_entry(handle, count as u16) {
                    Ok(line) => {
                        lines[count] = line;
                        count += 1;
                    }
                    Err(_) => break,
                }
            }
        }
    }
    let card = match start(&info, registers, dma, &lines[..count]) {
        Ok(card) => card,
        Err(code) => return code,
    };
    let mut card = Intel(card, handle, None);
    // The start line said the link: that look is the first, not a change.
    let _ = card.0.link_changed();
    nic_service::serve_lines(&mut card, "igb", requests, &lines[..count])
}
