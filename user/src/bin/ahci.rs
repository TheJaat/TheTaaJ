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

extern crate alloc;

use abi::{block, PciDeviceInfo};
use ahci::{layout, Dma, Failure, Hba};
use taaj::block_service::{self, Queued, DEPTH_MAX};
use taaj::{println, Handle};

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
    /// The controller's interrupt line - or, with several disks
    /// (ahci-ports-2), this disk's doorbell: a channel the line's thread
    /// rings at each interrupt, as one line cannot be waited on by
    /// several threads (whoever takes the count, the others miss it).
    interrupt: Option<Handle>,
    bell: bool,
    /// What each slot's command is, for the log if it fails: whether a
    /// write, its first sector, how many.
    flight: [(bool, u64, u32); DEPTH_MAX],
    /// Transfers that ended while an unaligned write waited for the disk
    /// to be idle (ahci-4kn-1), and the write itself: said by `finished`
    /// before the disk is asked.
    done: [Option<(usize, u8)>; DEPTH_MAX],
    /// The device's handle, for clients' memory to be mapped for it
    /// (K80); None if its DMA does not see the caches - its transfers
    /// are then copied through the slots, which are kept in step.
    direct: Option<Handle>,
    /// device-idle-2: init's channel, for run-time options (a power
    /// profile's `ahci.lpm=`) - the first disk's only, as init has one
    /// channel to the driver; the HBA's PCI vendor, for the quirks; and
    /// which change of `LPM_CHANGES` this disk's port has carried out.
    control: Option<Handle>,
    hba_vendor: u16,
    lpm_seen: u32,
    /// K246 (m7-power-1): not the disk init's first channels are for -
    /// not the system's - so a spinning one may stand by when idle; and
    /// the standby timer's code last set on it.
    other: bool,
    standby_set: Option<u8>,
}

/// K246: `ahci.standby=` - seconds without a command before a spinning
/// disk that is not the system's stops its platters (a power profile's
/// `device_idle_seconds`); u32::MAX while not given, and nothing is set.
static STANDBY_SECONDS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

/// `ahci.standby=` from option words, kept; a word that is no number
/// said and ignored. True if it was there.
fn take_standby(words: &str) -> bool {
    match ahci::standby_option(words) {
        None => false,
        Some(Ok(seconds)) => {
            STANDBY_SECONDS.store(seconds, core::sync::atomic::Ordering::Relaxed);
            true
        }
        Some(Err(word)) => {
            println!("[ahci] \"ahci.standby={word}\" is not a number of seconds (or off) - ignored");
            false
        }
    }
}

/// device-idle-2: counts the run-time changes of `LPM_OPTION`. The disk
/// on init's channel takes a change in and carries it out at once;
/// each other disk (its own thread, ahci-ports-2) carries it out at its
/// next pause (`Queued::idle`) - a disk nobody uses keeps its link as it
/// was until it is next asked something.
static LPM_CHANGES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// A disk's own sector size in its startup line (ahci-4kn-1): nothing
/// for 512 bytes, as before; ", 4096-byte sectors" for a 4Kn disk.
struct Logical(u32);

impl core::fmt::Display for Logical {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        if self.0 as usize == block::SECTOR { Ok(()) } else { write!(f, ", {}-byte sectors", self.0) }
    }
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

impl Sata {
    /// K246 (m7-power-1): a spinning disk that is not the system's told
    /// its standby timer (`ahci.standby=`), when it differs from the one
    /// set - at the start and at a profile's change, with nothing in
    /// flight. The system disk is never stood by (its log and its
    /// files' writes would spin it up again and again), nor a disk that
    /// does not say it spins (an SSD saves nothing by it).
    fn standby(&mut self) {
        let seconds = STANDBY_SECONDS.load(core::sync::atomic::Ordering::Relaxed);
        if !self.other || !self.disk.identity.spins() || seconds == u32::MAX || !self.disk.idle() {
            return;
        }
        let code = ahci::standby_code(seconds);
        if self.standby_set == Some(code) {
            return;
        }
        let (port, rpm) = (self.disk.port(), self.disk.identity.rotation);
        match self.disk.set_standby(code) {
            Ok(()) if code == 0 => println!("[ahci] port {port}: a {rpm} RPM disk, not the system's: its standby timer off"),
            Ok(()) => println!("[ahci] port {port}: a {rpm} RPM disk, not the system's: standby after {} s without a command (ATA IDLE, timer {code})", ahci::standby_seconds(code)),
            Err(failure) => println!("[ahci] port {port}: the disk refused its standby timer ({failure:?}) - not asked again"),
        }
        self.standby_set = Some(code);
    }

    /// A transfer that ended: its slot and block status, a failure said
    /// in the log.
    fn report(&mut self, slot: usize, result: Result<(), Failure>) -> (usize, u8) {
        if self.disk.lpm_dropped() {
            println!("[ahci] port {}: a link error with link power management on - the link is kept awake from now on", self.disk.port());
        }
        let (write, sector, count) = self.flight[slot];
        let what = if write { "write" } else { "read" };
        (slot, status(format_args!("{what} of sector {sector} (+{count})"), result))
    }

    /// `report`, kept for `finished` to say (ahci-4kn-1). A slot each, so
    /// there is always room.
    fn keep(&mut self, slot: usize, result: Result<(), Failure>) {
        let ended = self.report(slot, result);
        if let Some(free) = self.done.iter_mut().find(|d| d.is_none()) {
            *free = Some(ended);
        }
    }
}

impl Queued for Sata {
    fn sectors(&self) -> u64 {
        self.disk.identity.sectors
    }

    fn control(&self) -> Option<Handle> {
        self.control
    }

    /// An `options` message at run time (device-idle-2): init passing on
    /// a power profile's choice - `ahci.lpm=` as on the command line. A
    /// word not known is said and ignored, as at the start; a message
    /// without `ahci.lpm=` leaves the links alone. Every disk's port
    /// takes it: this one now, the others at their next pause.
    fn control_message(&mut self, message: &[u8]) {
        use core::sync::atomic::Ordering;
        let Some(words) = devices::options_words(message) else { return };
        // K246: the standby timer of the disks not the system's comes
        // with the same message (a profile's `ahci.standby=`).
        let standby = take_standby(words);
        let option = match ahci::lpm::given(words) {
            None if standby => None,
            None => return,
            Some(ahci::lpm::Option::Unknown(word)) => {
                println!("[ahci] \"ahci.lpm={word}\" is not known (off, force, max_performance, med_power_with_dipm or min_power) - ignored");
                if !standby {
                    return;
                }
                None
            }
            Some(ahci::lpm::Option::Off) => Some(1),
            Some(ahci::lpm::Option::Force) => Some(2),
            Some(ahci::lpm::Option::MinPower) => Some(3),
            Some(ahci::lpm::Option::Default) => Some(0),
        };
        if let Some(option) = option {
            LPM_OPTION.store(option, Ordering::Relaxed);
        }
        // Release: a disk that sees the new count sees the option.
        LPM_CHANGES.fetch_add(1, Ordering::Release);
        self.idle();
    }

    /// A run-time change of the link policy not yet carried out on this
    /// disk's port (device-idle-2): the plan for the option now, and one
    /// line when something changed.
    fn idle(&mut self) {
        use ahci::lpm::{Off, Plan};
        use core::sync::atomic::Ordering;
        let changes = LPM_CHANGES.load(Ordering::Acquire);
        if changes == self.lpm_seen {
            return;
        }
        self.lpm_seen = changes;
        self.standby();
        let port = self.disk.port();
        let plan = self.disk.lpm_plan(lpm_option(), self.hba_vendor);
        match self.disk.change_lpm(plan) {
            Ok(ahci::LpmChange::Unchanged) => {}
            Ok(ahci::LpmChange::On) => {
                let policy = if matches!(plan, Plan::On { slumber_first: true, .. }) { "min_power" } else { "med_power_with_dipm" };
                println!("[ahci] port {port}: link power management now on (Linux's {policy})");
            }
            Ok(ahci::LpmChange::Off) => println!(
                "[ahci] port {port}: link power management now off ({})",
                match plan {
                    Plan::Off(Off::Quirk(q)) => alloc::format!("\"{}\" is known to fail with it; ahci.lpm=force turns it on", q.model),
                    _ => "Linux's max_performance: the link kept awake".into(),
                }
            ),
            Ok(ahci::LpmChange::KeptAwake) => println!("[ahci] port {port}: link power management stays off - a link error turned it off"),
            Err(failure) => println!(
                "[ahci] port {port}: link power management: the disk refused a DIPM change ({failure:?}) - {}",
                if self.disk.lpm_on() { "left as it was" } else { "the link kept awake" }
            ),
        }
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
        if write && !self.disk.aligned(sector, count) {
            // A write not on a 4Kn disk's sectors' edges (ahci-4kn-1):
            // read back around it and written whole, start to finish -
            // so what is in flight ends first, kept for `finished`. No
            // other command starts until it is written: this returns
            // only then, and the service starts nothing meanwhile - a
            // queued write to the same disk sector between the read and
            // the write would be lost.
            let mut ended = [None; DEPTH_MAX];
            self.disk.finish_all(|other, result| ended[other] = Some(result));
            for (other, result) in ended.into_iter().enumerate() {
                if let Some(result) = result {
                    self.keep(other, result);
                }
            }
            let result = self.disk.write_unaligned(slot, sector, count);
            self.keep(slot, result);
            return block::OK;
        }
        self.disk.begin(slot, write, sector, count);
        block::OK
    }

    fn direct(&self) -> Option<Handle> {
        self.direct
    }

    /// K80: one PRD entry at the client's memory instead of the slot's.
    fn start_at(&mut self, slot: usize, write: bool, sector: u64, count: u32, at: u64) -> Option<u8> {
        // One PRD entry: an even address and count, at most 4 MiB - else
        // copied through the slot.
        if !ahci::prd_can_say(at, count.checked_mul(ahci::SECTOR as u32)?) {
            return None;
        }
        // Off a 4Kn disk's own sectors (ahci-4kn-1), through the slot too:
        // a read there needs the scratch around the client's bytes, and a
        // write a read of the sectors it shares first - `start` does both
        // (`write_unaligned`). Never refused: fs writes 512-byte sectors.
        if !self.disk.aligned(sector, count) {
            return None;
        }
        self.flight[slot] = (write, sector, count);
        self.disk.begin_at(slot, write, sector, count, at);
        Some(block::OK)
    }

    fn finished(&mut self) -> Option<(usize, u8)> {
        if let Some(done) = self.done.iter_mut().find_map(Option::take) {
            return Some(done);
        }
        let (slot, result) = self.disk.poll()?;
        Some(self.report(slot, result))
    }

    fn interrupt(&self) -> Option<Handle> {
        self.interrupt
    }

    /// A doorbell's rings are messages: taken, all of them, so the wait
    /// does not return at once for ever. (The service's interrupt_wait
    /// on a channel fails at once, WrongType, and is harmless.) A ring
    /// that comes after this is kept for the next wait: none is lost.
    fn interrupt_seen(&mut self) {
        if let (true, Some(bell)) = (self.bell, self.interrupt) {
            let mut ring = [0u8; 1];
            while matches!(taaj::object_wait_until(&[bell], taaj::ticks()), Ok(Some(_))) {
                if taaj::receive(bell, &mut ring, &mut []).is_err() {
                    break;
                }
            }
        }
    }

    fn flush(&mut self) -> u8 {
        status(format_args!("flush"), self.disk.flush())
    }

    /// J117: TRIM, where the disk says it takes it - in the disk's own
    /// sectors (8 of 512 bytes on a 4Kn disk: only whole ones are
    /// trimmed), one block of ranges a request.
    fn discard_limits(&self) -> Option<(u32, u32)> {
        self.disk.identity.trim.then_some((self.disk.logical() / ahci::SECTOR as u32, ahci::TRIM_SECTORS_MAX))
    }

    /// block::IDENTITY (installer-gui-1): the disk's model and serial
    /// number, and its own logical sector size.
    fn identity(&self) -> Option<(&[u8], &[u8], u32)> {
        Some((self.disk.identity.model().as_bytes(), self.disk.identity.serial().as_bytes(), self.disk.logical()))
    }

    fn discard(&mut self, first: u64, count: u32) -> u8 {
        status(format_args!("discard of sector {first} (+{count})"), self.disk.discard(first, count))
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

/// The controller's registers mapped, checked: their base and size.
fn registers_of(info: &PciDeviceInfo, registers: Handle) -> Result<(*mut u8, usize), i64> {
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
    // SAFETY: inside the mapping (checked above).
    Ok((unsafe { page.add(offset) }, size))
}

/// A DMA memory handle, mapped, as `Dma`: all of it - how much there is
/// decides how many commands may be in flight (the device table gives
/// room for 8). An extra disk's (ahci-ports-2) size is asked of the
/// kernel; its physical address is init's, told after the description.
fn dma_of(dma: Handle, physical: u64, size: Option<usize>) -> Result<Dma, i64> {
    let size = match size {
        Some(size) => size,
        None => taaj::memory_size(dma).map_err(|_| 4)? as usize,
    };
    if size < layout::needed(DATA_MAX) {
        println!("[ahci] too little DMA memory for a disk");
        return Err(4);
    }
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `physical` is where the kernel says it is.
    Ok(unsafe { Dma::new(memory, physical, size) })
}

/// A disk started on `port` (None: the first with a disk), said in the
/// log as before.
/// `ahci.lpm=` from the command line (ahci-alpm-1): 0 as given by
/// default, 1 off, 2 force, 3 min_power (device-idle-1) - set once in
/// `main`, read by every disk's `start`.
static LPM_OPTION: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn lpm_option() -> ahci::lpm::Option<'static> {
    match LPM_OPTION.load(core::sync::atomic::Ordering::Relaxed) {
        1 => ahci::lpm::Option::Off,
        2 => ahci::lpm::Option::Force,
        3 => ahci::lpm::Option::MinPower,
        _ => ahci::lpm::Option::Default,
    }
}

/// Link power management for a disk just started (ahci-alpm-1, K83),
/// and the log line saying which applied.
fn start_lpm(disk: &mut ahci::Disk<Registers>, hba_vendor: u16) {
    use ahci::lpm::{Off, Plan};
    let port = disk.port();
    let plan = disk.lpm_plan(lpm_option(), hba_vendor);
    match plan {
        Plan::Off(Off::ByOption) => println!("[ahci] port {port}: link power management off (ahci.lpm=off or max_performance on the command line)"),
        Plan::Off(Off::External) => println!("[ahci] port {port}: link power management off - a hot-plug or external port"),
        Plan::Off(Off::HostHasNone) => println!("[ahci] port {port}: link power management: the controller has no partial or slumber state"),
        Plan::Off(Off::NothingToUse) => println!("[ahci] port {port}: link power management: neither HIPM nor DIPM can be used"),
        Plan::Off(Off::Quirk(q)) => println!(
            "[ahci] port {port}: link power management off - \"{}\" is known to fail with it{} (Linux's quirk list); ahci.lpm=force turns it on",
            q.model,
            match q.when {
                ahci::lpm::When::Always => "",
                ahci::lpm::When::Sata1 => " as a SATA-1 disk",
                ahci::lpm::When::AtiOrAmdHba => " behind an ATI or AMD controller",
            }
        ),
        Plan::On { hipm, dipm, ipm, forced, slumber_first } => {
            if let Some(q) = forced {
                println!("[ahci] port {port}: link power management forced on (ahci.lpm=force), though \"{}\" is known to fail with it", q.model);
            }
            match disk.enable_lpm(plan) {
                Ok(()) => println!(
                    "[ahci] port {port}: link power management on (Linux's {}): HIPM {}, DIPM {}, partial {}, slumber {}",
                    // The policy the plan came to (device-idle-1): min_power
                    // only where slumber first could be set.
                    if slumber_first { "min_power" } else { "med_power_with_dipm" },
                    if hipm { "on" } else { "off" },
                    if dipm { "on" } else { "off" },
                    if ipm & ahci::port::SCTL_IPM_NO_PARTIAL == 0 { "allowed" } else { "not" },
                    if ipm & ahci::port::SCTL_IPM_NO_SLUMBER == 0 { "allowed" } else { "not" },
                ),
                Err(failure) => println!("[ahci] port {port}: link power management: the disk refused DIPM ({failure:?}) - the link kept awake"),
            }
        }
    }
}

fn start(info: &PciDeviceInfo, (base, size): (*mut u8, usize), dma: Dma, interrupt: Option<Handle>, rung: bool, port: Option<usize>) -> Result<Sata, i64> {
    // `rung`: the line is another thread's, which rings this disk's
    // doorbell (`several`). The disk does not wait on the line itself,
    // but its port must raise it all the same: switched off (as it was,
    // ahci64-test on night-b19), nothing rang, and every transfer ended
    // only at `serve_queued`'s look once a second.
    let interrupts = interrupt.is_some() || rung;
    let hba = Registers { base, size, interrupt };
    let disk = ahci::Disk::start_on(hba, dma, interrupts, port).map_err(|why| {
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
        "[ahci] AHCI {major}.{minor} controller at {:02x}:{:02x}.{}, {} ports; disk on port {}: {}, {} sectors ({} MiB){}, {}, {}",
        info.bus,
        info.device,
        info.function,
        disk.ports,
        disk.port(),
        disk.identity.model(),
        sectors,
        sectors / 2048,
        // A 4Kn disk (ahci-4kn-1) says so; 512-byte ones as before.
        Logical(disk.logical()),
        Depth(disk.queued(), disk.depth().min(DEPTH_MAX)),
        match (info.msix, info.msi, interrupts) {
            (_, _, false) => "polled",
            (true, ..) => "MSI-X interrupts",
            (_, true, _) => "MSI interrupts",
            _ => "its pin's interrupts (wired)",
        }
    );
    let mut disk = disk;
    start_lpm(&mut disk, info.vendor_id);
    // J117: a line of its own, as nvme's.
    if disk.identity.trim {
        println!("[ahci] takes discards: TRIM, up to {} sectors each", ahci::TRIM_SECTORS_MAX);
    }
    Ok(Sata { disk, interrupt, bell: false, flight: [(false, 0, 0); DEPTH_MAX], done: [None; DEPTH_MAX], direct: None, control: None, hba_vendor: info.vendor_id, lpm_seen: 0, other: false, standby_set: None })
}

/// A Sata moved to the thread that serves it (ahci-ports-2). Not Send by
/// itself, for its raw pointers: the registers' mapping, shared by every
/// disk - each writes only its own port's registers and its own bit of
/// the controller's interrupt status (ahci::Disk::start_on) - and its
/// own DMA memory, which only that thread touches from then on.
struct Moved(Sata);
// SAFETY: as above - moved once, used by one thread only.
unsafe impl Send for Moved {}

/// How many disks one controller is driven for, the first included: the
/// first and init's three more for the installer (devices::TARGETS).
const DISKS_MAX: usize = 4;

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
    // of it), its DMA memory (init's), its description (and the extra
    // disks', ahci-ports-3), and requests.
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

    // The description - after init's extra disks, if it offers any
    // (ahci-ports-3): a message each of the DMA memory's physical address
    // (8 bytes, little-endian) with its handle, writers and readers, for
    // each more disk it would name. They come first, so that all of them
    // are here when the description is.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut extras: alloc::vec::Vec<(Handle, u64, Handle, Handle)> = alloc::vec::Vec::new();
    // Which of the controller's disks init's first channels are for
    // (sata-disks-1): the system's need not be on the first port.
    let mut chosen = 0;
    let described = loop {
        let mut handles = [0u64; 3];
        match taaj::receive(device, &mut message, &mut handles) {
            Ok((8, 3)) if extras.len() < DISKS_MAX - 1 => {
                let physical = u64::from_le_bytes(message[..8].try_into().unwrap_or([0; 8]));
                extras.push((handles[0], physical, handles[1], handles[2]));
            }
            Ok((_, 3)) => {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
            }
            // Its options from the command line (ahci-alpm-1): before
            // the description, with no handles.
            Ok((n, 0)) if devices::options_words(&message[..n]).is_some() => {
                let words = devices::options_words(&message[..n]).unwrap_or("");
                let option = match ahci::lpm::option(words) {
                    ahci::lpm::Option::Off => 1,
                    ahci::lpm::Option::Force => 2,
                    ahci::lpm::Option::MinPower => 3,
                    ahci::lpm::Option::Unknown(word) => {
                        println!("[ahci] \"ahci.lpm={word}\" is not known (off, force, max_performance, med_power_with_dipm or min_power) - ignored");
                        0
                    }
                    ahci::lpm::Option::Default => 0,
                };
                LPM_OPTION.store(option, core::sync::atomic::Ordering::Relaxed);
                take_standby(words);
                chosen = ahci::first_option(words);
            }
            Ok((n, _)) => break &message[..n],
            Err(_) => break &[][..],
        }
    };
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[ahci] no usable device description");
        return 2;
    };
    // An AHCI controller: its registers in BAR 5 ("ABAR"), MSI-X if it has it, else MSI, else none.
    // MSI-X, MSI, else its pin (K14), level and perhaps shared: `look`
    // clears the port's and the controller's status (PxIS, IS) on every
    // wake, which lets the pin down; a wake that was another device's
    // finds nothing and costs one look.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 5, &[abi::device::MSIX, abi::device::MSI, abi::device::WIRED], "ahci") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[ahci] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let Ok(mapped) = registers_of(&info, registers) else { return 2 };
    let first = match dma_of(dma, info.dma_physical, Some(info.dma_size as usize)) {
        Ok(first) => first,
        Err(code) => return code,
    };
    // K80: clients' memory mapped for the HBA through the IOMMU, where
    // its DMA sees the caches - for every disk on the controller: one
    // device, one handle.
    let direct = taaj::device::coherent(handle).then_some(handle);
    if extras.is_empty() && chosen == 0 {
        let mut sata = match start(&info, mapped, first, interrupt, false, None) {
            Ok(sata) => sata,
            Err(code) => return code,
        };
        sata.direct = direct;
        // device-idle-2: init's channel stays open after the description
        // - a power profile's change comes on it as an `options` message.
        sata.control = Some(device);
        return block_service::serve_queued(&mut sata, "ahci", writers, readers);
    }
    several(&info, mapped, first, interrupt, (writers, readers), &extras, chosen, direct, device)
}

/// Several disks on the controller (ahci-ports-2, K9): every port with a
/// disk, the one `chosen` on init's first channels (`ahci::
/// serving_order`), each other in order on the next extra; each served by a thread of its own, its interrupt rung on
/// its doorbell by one thread that waits on the line. Extras with no
/// disk left for them have their channels closed: whoever asks there is
/// told at once that nobody answers.
///
/// `control`: init's channel (device-idle-2), listened to by the disk on
/// init's first channels.
#[allow(clippy::too_many_arguments)]
fn several(info: &PciDeviceInfo, mapped: (*mut u8, usize), first: Dma, interrupt: Option<Handle>, channels: (Handle, Handle), extras: &[(Handle, u64, Handle, Handle)], chosen: usize, direct: Option<Handle>, control: Handle) -> i64 {
    let mut look = Registers { base: mapped.0, size: mapped.1, interrupt: None };
    if let Err(why) = ahci::take_over(&mut look) {
        println!("[ahci] the controller would not start: {why}");
        return 5;
    }
    let found = ahci::disk_ports(&mut look, &first);
    let in_order: alloc::vec::Vec<usize> = (0..32).filter(|n| found & 1 << n != 0).collect();
    println!("[ahci] the controller's disks: ports {:?}; {} more channels from init", in_order, extras.len());
    let (ports, count) = ahci::serving_order(found, chosen);
    let ports = &ports[..count];
    let Some(&port) = ports.first() else {
        match in_order.len() {
            0 => println!("[ahci] the controller would not start: no disk is attached"),
            disks => println!("[ahci] disk {} was asked for, of {disks}: not served", chosen + 1),
        }
        return 5;
    };
    // Every disk polls when it waits itself (IDENTIFY, a flush): the line
    // is the ringing thread's alone. Its port raises it all the same.
    let mut disks = alloc::vec::Vec::new();
    match start(info, mapped, first, None, interrupt.is_some(), Some(port)) {
        Ok(sata) => disks.push((sata, channels)),
        Err(code) => return code,
    }
    for (n, &(dma, physical, writers, readers)) in extras.iter().enumerate() {
        let started = ports.get(n + 1).copied().ok_or(0).and_then(|port| {
            let dma = dma_of(dma, physical, None)?;
            start(info, mapped, dma, None, interrupt.is_some(), Some(port))
        });
        match started {
            Ok(sata) => disks.push((sata, (writers, readers))),
            Err(_) => {
                for handle in [writers, readers, dma] {
                    let _ = taaj::close(handle);
                }
            }
        }
    }
    // The doorbells, and the thread that rings them.
    if let Some(line) = interrupt {
        let mut bells = alloc::vec::Vec::new();
        for (sata, _) in disks.iter_mut() {
            if let Ok((ring, bell)) = taaj::channel_create() {
                sata.interrupt = Some(bell);
                sata.bell = true;
                bells.push(ring);
            }
        }
        let rung = taaj::thread::spawn(move || loop {
            if taaj::object_wait(&[line]).is_err() {
                return;
            }
            let _ = taaj::interrupt_wait(line); // pending: returns at once
            for &ring in &bells {
                // A full doorbell has rung already: the disk will look.
                let _ = taaj::send(ring, &[1], &[]);
            }
        });
        if rung.is_err() {
            println!("[ahci] no thread for the interrupt: the disks poll");
            for (sata, _) in disks.iter_mut() {
                sata.interrupt = None;
                sata.bell = false;
            }
        }
    }
    for (sata, _) in disks.iter_mut() {
        sata.direct = direct;
    }
    // K246: every disk but the first - init's, the system's - may stand
    // by when idle, if it spins: its timer set now, before it is served.
    for (sata, _) in disks.iter_mut().skip(1) {
        sata.other = true;
        sata.standby();
    }
    let (mut main, (writers, readers)) = disks.remove(0);
    main.control = Some(control);
    let mut served = alloc::vec::Vec::new();
    // The other disks' threads' codes, the worst kept (the review of
    // k16-1): a second disk whose shutdown at SIGTERM failed (6) made the
    // process end 0 all the same, as only the main disk's code was
    // returned.
    static OTHERS: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
    for (sata, (writers, readers)) in disks {
        let moved = Moved(sata);
        match taaj::thread::spawn(move || {
            let mut moved = moved;
            let port = moved.0.disk.port();
            let code = block_service::serve_queued(&mut moved.0, "ahci", writers, readers);
            println!("[ahci] the disk on port {port} is no longer served ({code})");
            OTHERS.fetch_max(code, core::sync::atomic::Ordering::SeqCst);
        }) {
            Ok(thread) => served.push(thread),
            Err(error) => println!("[ahci] no thread for a disk: {error:?}"),
        }
    }
    let code = block_service::serve_queued(&mut main, "ahci", writers, readers);
    // The others may still be in use: the process ends with the last.
    for thread in served {
        thread.join();
    }
    // The main disk's failure first; else any other's.
    if code == 0 { OTHERS.load(core::sync::atomic::Ordering::SeqCst) } else { code }
}