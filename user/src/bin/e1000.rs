//! e1000 - the Intel Ethernet card's driver: the 82540EM that QEMU and
//! VirtualBox give a guest, the 82574L, and their family.
//!
//! What the driver does with the card is in the `e1000` crate, tested
//! there against a simulated card; this program gives it the card's
//! real registers and its real DMA memory, and serves it with the same
//! protocol as `nic` (`taaj::nic_service`). The network stack cannot
//! tell the two apart.
//!
//! Startup handles, from init - the same as nic's:
//!   1  the card's registers: the memory of its BAR 0, uncached
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo comes first
//!   4  the request channel (abi::nic)
//!   5  the card's interrupt (MSI), if it has one - else polled. The
//!      82540EM has only the old interrupt pin, which needs ACPI's
//!      routing tables to find: it is polled, a tick at a time.
//!
//! Before its description, init may send an `options` message: the
//! command line's `e1000.` words (K83, big-pm-1: `e1000.idle=SECONDS`,
//! runtime power management - the card in D3hot after that long without
//! a frame in or out, woken by the next frame a client sends; K246:
//! `e1000.itr=N`, at most N interrupts a second, Linux's 20000 if not
//! said, `off` for no limit).
//!
//! On a restart init gives the new driver the same memory and
//! registers. The crate's `Card::start` resets the card, which forgets
//! the old driver's rings.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{nic, PciDeviceInfo};
use e1000::{layout, reg, Bus, Dma};
use taaj::nic_service::{self, Address, IdleSleep};
use taaj::{println, Handle};

taaj::program!(main);

/// The last register the driver uses is RAH0: the registers given must
/// reach past it.
const REGISTERS_NEEDED: usize = reg::RAH0 + 4;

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
        // Little-endian, as every 82540EM/82574L register is (TheTaaJ K163).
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

/// The card, and whether it cuts segments up (K58: every model here
/// but the 82543GC, which is older than TSO); its device handle, for its
/// power state (K83); and what its runtime sleep needs (big-pm-1).
struct Intel(e1000::Card<Registers>, bool, Handle, Runtime);

/// How the card's interrupts were set up: done again after a wake.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Interrupts {
    Polled,
    Msi,
    /// The 82574L's vectors for receive, transmit and the rest (K79).
    Msix(u8, u8, u8),
}

impl Interrupts {
    /// On, and throttled to `rate` a second at most (K246: 0 for no
    /// limit) - again after every reset, which clears both.
    fn enable(self, card: &mut e1000::Card<Registers>, rate: u32) {
        match self {
            Interrupts::Polled => return,
            Interrupts::Msi => card.enable_interrupts(),
            Interrupts::Msix(receive, transmit, other) => card.enable_msix(receive, transmit, other),
        }
        card.moderate(rate);
    }
}

/// K83 (big-pm-1): runtime power management's part of the driver.
struct Runtime {
    /// Ticks without a frame before D3hot (`e1000.idle=`); 0: never.
    idle_after: u64,
    interrupts: Interrupts,
    /// K246: interrupts a second at most (`e1000.itr=`); 0, no limit.
    rate: u32,
}

/// How long a woken card's link is waited for before frames go out:
/// a real PHY negotiates again after the reset (about 2-3 s); QEMU's is
/// up at once. Past this the frames go anyway, as at a cable pulled.
const LINK_WAIT: u64 = 4 * abi::TICKS_PER_SECOND;

impl nic_service::Card for Intel {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.0.address
    }

    /// Read when asked: the card's status register says it now.
    fn link_up(&mut self) -> bool {
        self.0.link_up()
    }

    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.0.receive(&mut |frame: Option<&[u8]>, checked: bool| pass(frame, checked));
    }

    /// Checksums both ways; segments too, on all but the oldest (K58).
    fn offloads(&self) -> u8 {
        nic::OFFLOAD_CHECKSUM | nic::OFFLOAD_CHECKED | if self.1 { nic::OFFLOAD_SEGMENT } else { 0 }
    }

    fn send_hinted(&mut self, frame: &[u8], hint: nic::Hint) -> bool {
        let offload = e1000::Offload { checksum_start: usize::from(hint.checksum_start), checksum_offset: usize::from(hint.checksum_offset), segment: usize::from(hint.segment) };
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

    /// The card interrupts for every frame it sends (TXDW), so when it
    /// is full the next interrupt is the one that says it has room.
    fn transmit_full(&mut self) -> bool {
        self.0.transmit_full()
    }

    /// The frames of the batch told to the card at once: one TDT write
    /// (net-fast-1).
    fn kick(&mut self) {
        self.0.kick();
    }

    fn interrupt_seen(&mut self) {
        // Reading the cause is the answer; what the cause was does not
        // matter - the service looks at both rings after every interrupt.
        let _ = self.0.interrupt_seen();
    }

    /// Line n is MSI-X entry n. An entry of its own for receive or for
    /// transmit, not shared with the rest (the link): its causes cleared
    /// themselves, and ICR is not read (net-fast-1).
    fn interrupt_seen_on(&mut self, line: usize) {
        match self.3.interrupts {
            Interrupts::Msix(receive, transmit, other) if (line == usize::from(receive) || line == usize::from(transmit)) && line != usize::from(other) => self.0.queue_interrupt_seen(),
            _ => {
                let _ = self.0.interrupt_seen();
            }
        }
    }

    /// K83 (m7-power-1): put to sleep when the driver ends - stopped
    /// (`service stop`, shutdown) or with no clients left - as Linux's
    /// e1000 does at its shutdown without wake-on-LAN.
    fn sleeps_at_end(&self) -> bool {
        true
    }

    /// Quiet, then D3hot. A card without PCI power management (QEMU's
    /// 82540EM has none) stays in D0, quiet. The next driver puts it
    /// back in D0 at its start (`awake`).
    fn sleep(&mut self) -> alloc::string::String {
        self.0.quiesce();
        match taaj::device::power(self.2, abi::device::D3HOT) {
            Ok(_) => alloc::string::String::from("the card quiet, in D3hot"),
            Err(error) => alloc::format!("the card quiet; it has no power state to go to ({error:?}) - left in D0"),
        }
    }

    fn idle_after(&self) -> u64 {
        self.3.idle_after
    }

    fn idle_now(&mut self) -> bool {
        self.0.idle()
    }

    /// K83 (big-pm-1): as `sleep`, the service running on. A card whose
    /// power state would not change is set up again at once.
    fn idle_sleep(&mut self) -> IdleSleep {
        self.0.quiesce();
        match taaj::device::power(self.2, abi::device::D3HOT) {
            Ok(_) => IdleSleep::Asleep(alloc::string::String::from("the card quiet, in D3hot")),
            Err(error) => match self.0.wake() {
                Ok(()) => {
                    self.3.interrupts.enable(&mut self.0, self.3.rate);
                    IdleSleep::Refused(alloc::format!("no power state to go to ({error:?})"))
                }
                // Quiet and not set up again: of no use - init starts
                // the driver afresh, as when a wake fails (the review).
                Err(why) => IdleSleep::Broken(alloc::format!("no power state to go to ({error:?}), then {why}")),
            },
        }
    }

    /// D0 - the kernel writes back the card's configuration and MSI-X
    /// entries - then set up again: rings, interrupts, groups; then its
    /// link, for at most LINK_WAIT.
    fn idle_wake(&mut self, groups: &[[u8; nic::ADDRESS]]) -> Result<alloc::string::String, alloc::string::String> {
        let start = taaj::ticks();
        taaj::device::power(self.2, abi::device::D0).map_err(|error| alloc::format!("D0 refused ({error:?})"))?;
        self.0.wake().map_err(alloc::string::String::from)?;
        self.3.interrupts.enable(&mut self.0, self.3.rate);
        self.0.set_groups(groups);
        let deadline = taaj::ticks() + LINK_WAIT;
        let mut up = self.0.link_up();
        while !up && taaj::ticks() < deadline {
            taaj::sleep(1);
            up = self.0.link_up();
        }
        let took = (taaj::ticks() - start) * (1000 / abi::TICKS_PER_SECOND);
        Ok(alloc::format!("D3hot -> D0, set up again, link {} in {took} ms", if up { "up" } else { "still down" }))
    }
}

/// K83 (m7-power-1): the card in D0 before it is set up - a driver before
/// this one (`sleep`) or the firmware may have left it in D3hot, where
/// its registers do not answer. Out of D3hot it was reset, which
/// `Card::start` does anyway; before its BAR and interrupt are claimed,
/// since the kernel puts back the configuration it had going to sleep.
/// Said only when it was asleep. Whether the card has power management
/// at all (big-pm-1: else it is never put to sleep while running).
fn awake(handle: Handle) -> bool {
    match taaj::device::power(handle, abi::device::D0) {
        Ok(abi::device::D3HOT) => println!("[e1000] the card was in D3hot - back in D0 (K83)"),
        Ok(before) if before != abi::device::D0 => println!("[e1000] the card was in D{before} - back in D0 (K83)"),
        Ok(_) => {}
        Err(_) => return false,
    }
    true
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[e1000] cannot map {what}: {error:?}");
        4
    })
}

/// The 82574L's MSI-X vectors for receive, transmit and the rest, by
/// how many lines the kernel gave (K79): each its own; receive and the
/// rest sharing the first; or all on one.
fn vectors(lines: usize) -> (u8, u8, u8) {
    match lines {
        3.. => (0, 1, 2),
        2 => (0, 1, 0),
        _ => (0, 0, 0),
    }
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, lines: &[Handle], rate: u32) -> Result<(e1000::Card<Registers>, bool, Interrupts), i64> {
    let interrupt = lines.first().copied();
    let model = e1000::model(info.vendor_id, info.device_id);
    // Where the registers begin in the mapping, and whether they all
    // fit in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if model.is_none() || !info.registers_in_memory() || !fits || size < REGISTERS_NEEDED || (info.dma_size as usize) < layout::NEEDED {
        println!("[e1000] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the card's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, layout::NEEDED) };
    let mut card = e1000::Card::start(Registers { base, size }, dma).map_err(|why| {
        println!("[e1000] the card would not start: {why}");
        5
    })?;
    let (receive, transmit, other) = vectors(lines.len());
    let interrupts = match (interrupt.is_some(), info.msix) {
        (true, true) => Interrupts::Msix(receive, transmit, other),
        (true, false) => Interrupts::Msi,
        (false, _) => Interrupts::Polled,
    };
    // TDT once a batch, RDT once 16 buffers are given back (net-fast-1):
    // nic_service calls `kick` after each batch and before it waits.
    // (Send interrupts stay on: asked for only while the ring was full,
    // a reply took a quarter longer on QEMU's 82574L, for no more
    // throughput - measured.)
    card.batch_sends();
    card.give_back_in_batches();
    interrupts.enable(&mut card, rate);
    let segments = model.is_some_and(|name| name != "82543GC");
    if segments {
        card.allow_segments();
    }
    println!(
        "[e1000] Intel {} at {:02x}:{:02x}.{}: address {}, link {}, rings of {} and {}, {}",
        model.unwrap_or("?"),
        info.bus,
        info.device,
        info.function,
        Address(card.address),
        if card.link_up() { "up" } else { "down" },
        e1000::RX_DESCRIPTORS,
        e1000::TX_DESCRIPTORS,
        match (interrupt.is_some(), info.msix, lines.len()) {
            (false, _, _) => "polled",
            (true, false, _) => "MSI interrupts",
            (true, true, 1) => "MSI-X interrupts, one entry for everything",
            (true, true, _) => "MSI-X interrupts",
        }
    );
    if info.msix && lines.len() > 1 {
        // The kernel raises entry n on CPU n, round the CPUs there are;
        // its `[pci] ...: MSI-X entry n` lines say where each goes.
        println!("[e1000] MSI-X: receive on entry {receive}, transmit on entry {transmit}, the link and the rest on entry {other}, each entry's line on CPU (entry, round the CPUs)");
    }
    Ok((card, segments, interrupts))
}

fn main() -> i64 {
    // The device's handle (K75: its registers and interrupt are asked
    // of it), its DMA memory (init's), its description, and requests.
    let (Some(handle), Some(dma), Some(device), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[e1000] started without its device");
        return 1;
    };

    // Its options first, if init sends any (big-pm-1); then its
    // description.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut idle_seconds = 0;
    let mut rate = e1000::THROTTLE_DEFAULT;
    let described = loop {
        match taaj::receive(device, &mut message, &mut []) {
            Ok((n, _)) => match devices::options_words(&message[..n]) {
                Some(words) => {
                    match devices::runtime_pm::idle_option(words, "e1000") {
                        Ok(chosen) => idle_seconds = chosen.unwrap_or(idle_seconds),
                        Err(word) => println!("[e1000] \"e1000.idle={word}\" is not known (off, or seconds) - ignored"),
                    }
                    match e1000::throttle_option(words) {
                        Ok(chosen) => rate = chosen.unwrap_or(rate),
                        Err(word) => println!("[e1000] \"e1000.itr={word}\" is not known (off, or interrupts a second) - ignored"),
                    }
                }
                None => break &message[..n],
            },
            Err(_) => break &[][..],
        }
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[e1000] no usable device description");
        return 2;
    };
    // Its registers in BAR 0. The 82574L (K79): MSI-X, its causes on
    // vectors of their own (IVAR) - receive, transmit, the rest - as
    // many as the kernel gives lines for (fewer: shared; one: all on
    // it); without MSI-X, MSI. Every other model: MSI (the 82540EM QEMU
    // gives by default has none). Then, for each, its pin (K14: wired
    // where the firmware's `_PRT` says, if init could ask power), else
    // no interrupt. A pin's line may be shared (level, active low):
    // nic_service reads ICR on every wake, so a wake that was another
    // device's costs one look and nothing more.
    let msix_card = e1000::model(info.vendor_id, info.device_id) == Some("82574L");
    let kinds: &[u64] = if msix_card { &[abi::device::MSIX, abi::device::MSI, abi::device::WIRED] } else { &[abi::device::MSI, abi::device::WIRED] };
    // Woken first (K83): out of D3hot the kernel writes back the
    // configuration the card had when it went there, which would undo an
    // interrupt set up before it.
    let managed = awake(handle);
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, kinds, "e1000") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[e1000] the card's registers or interrupt: {error:?}");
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
    let mut card = match start(&info, registers, dma, &lines[..count], rate) {
        Ok((card, segments, interrupts)) => Intel(card, segments, handle, Runtime { idle_after: 0, interrupts, rate }),
        Err(code) => return code,
    };
    // K246: the card's own power saving - fewer interrupts, so fewer
    // wake-ups of the CPUs under traffic (Linux's InterruptThrottleRate).
    match (card.3.interrupts, rate) {
        (Interrupts::Polled, _) => {}
        (_, 0) => println!("[e1000] interrupts not throttled (e1000.itr=off)"),
        (Interrupts::Msix(..), rate) => println!("[e1000] interrupts throttled: at most {rate} a second (ITR and each vector's EITR {})", e1000::throttle_interval(rate)),
        (Interrupts::Msi, rate) => println!("[e1000] interrupts throttled: at most {rate} a second (ITR {})", e1000::throttle_interval(rate)),
    }
    // K83 (big-pm-1): runtime power management, if asked for.
    match (idle_seconds, managed) {
        (0, _) => {}
        (seconds, true) => {
            card.3.idle_after = seconds * abi::TICKS_PER_SECOND;
            println!("[e1000] runtime power (e1000.idle={seconds}): D3hot after {seconds} s without a frame in or out, woken by the next frame to send; frames from the wire meanwhile are lost");
        }
        (seconds, false) => println!("[e1000] e1000.idle={seconds} asked, but the card has no PCI power management: it stays on"),
    }
    nic_service::serve_lines(&mut card, "e1000", requests, &lines[..count])
}
