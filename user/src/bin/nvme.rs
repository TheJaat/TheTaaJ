//! nvme - the NVMe disk driver: a disk on an NVMe controller, from ring 3.
//!
//! The controller is any vendor's - the kernel hands on whatever PCI
//! function says it is one (class 01.08.02). What the driver does is in
//! the `nvme` crate, tested there against a simulated controller; this
//! program gives it the controller's real registers, its real DMA memory
//! and a way to wait, and serves the first namespace with the same
//! protocol as `blk` and `ahci` (`taaj::block_service`). fs cannot tell
//! the three apart.
//!
//! Startup handles, from init - the same as blk's and ahci's:
//!   1  the controller's registers: the memory of its BAR 0, uncached,
//!      cut short of the MSI-X table if that is in BAR 0 too
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo comes first
//!   4  the request channel (abi::block): reads and writes - for fs
//!   5  a second request channel: reads only
//!   6  the controller's interrupt (MSI-X or MSI), if it has one -
//!      else the driver polls
//!
//! Several I/O queues (K79): with MSI-X, up to nvme::QUEUES_MAX, each
//! answering on an MSI-X entry of its own, which the kernel raises on a
//! CPU of its own - the controller's answers taken, and this driver
//! woken, by whichever CPU is the queue's. As many as the controller's
//! table has entries and it allows queues; with MSI, or none, one.
//!
//! Several commands in flight at once (K10): as many slots as the DMA
//! memory has (`nvme::layout::needed_for`; the device table gives 8),
//! each a command of its own in the one I/O queue, answered in whatever
//! order the controller finishes them (`taaj::block_service::
//! serve_queued`). A write of part of a 4 KiB block still goes start to
//! finish (it reads the block first); the crate keeps the answers of the
//! others meanwhile.
//!
//! On a restart init gives the new driver the same memory and
//! registers. The crate's `Disk::start` turns the controller off before
//! giving it new queues, which makes it forget the old driver's.

#![no_std]
#![no_main]

use abi::{block, PciDeviceInfo};
use nvme::{layout, reg, Bus, Dma, Failure};
use taaj::block_service::{self, Queued, DEPTH_MAX};
use taaj::{println, Handle};

taaj::program!(main);

/// The controller's registers, mapped here, and its interrupts: the
/// first (entry 0), and the more queues' (K79).
struct Registers {
    base: *mut u8,
    size: usize,
    interrupt: Option<Handle>,
    more: [Handle; nvme::QUEUES_MAX - 1],
    more_count: usize,
}

impl Bus for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is). Volatile:
        // each read is a question to the controller.
        // Little-endian, as every NVMe register is (TheTaaJ K163).
        u32::from_le(unsafe { self.base.add(register).cast::<u32>().read_volatile() })
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: as for `read`.
        unsafe { self.base.add(register).cast::<u32>().write_volatile(value.to_le()) }
    }

    /// With an interrupt: until one fires, or the next tick. The count
    /// of interrupts is the kernel's, so one that fired before the wait
    /// is not lost - the wait returns at once. Polled: give the CPU away.
    fn pause(&mut self) {
        match self.interrupt {
            Some(line) => {
                let mut lines = [line; nvme::QUEUES_MAX];
                lines[1..=self.more_count].copy_from_slice(&self.more[..self.more_count]);
                let lines = &lines[..=self.more_count];
                if let Ok(Some(n)) = taaj::object_wait_until(lines, taaj::ticks() + 1) {
                    let _ = taaj::interrupt_wait(lines[n]); // pending: returns at once
                }
            }
            None => taaj::yield_now(),
        }
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

struct Nvme {
    disk: nvme::Disk<Registers>,
    interrupt: Option<Handle>,
    /// The more queues' interrupts (K79), as many as there are queues
    /// after the first.
    more: [Handle; nvme::QUEUES_MAX - 1],
    more_count: usize,
    /// Transfers done start to finish (`start`), their answers not yet
    /// given (`finished`).
    done: [Option<(usize, u8)>; DEPTH_MAX],
    /// The device's handle, for clients' memory to be mapped for it
    /// (K80); None if its DMA does not see the caches - its transfers
    /// are then copied through the slots, which are kept in step.
    direct: Option<Handle>,
    /// device-idle-2: init's channel, for run-time options (a power
    /// profile's `nvme.apst=`), and the APST quirk found at the start -
    /// the drive and the machine do not change, so it still holds.
    control: Option<Handle>,
    apst_quirk: Option<&'static nvme::Quirk>,
}

/// A transfer's or a flush's failure, said on the log; its block status.
fn status(what: &str, sector: u64, count: u32, result: Result<(), Failure>) -> u8 {
    match result {
        Ok(()) => block::OK,
        Err(Failure::Status(status)) => {
            println!(
                "[nvme] {what} of sector {sector} (+{count}) failed: status type {}, code {:#04x}",
                status >> 8,
                status & 0xFF
            );
            block::IO_ERROR
        }
        Err(Failure::TimedOut) => {
            println!("[nvme] {what} of sector {sector} (+{count}): no answer - the controller was reset");
            block::IO_ERROR
        }
        Err(Failure::Fatal) => {
            println!("[nvme] {what} of sector {sector} (+{count}): the controller failed - it was reset");
            block::IO_ERROR
        }
    }
}

impl Queued for Nvme {
    fn sectors(&self) -> u64 {
        self.disk.sectors() // 512 bytes each, whatever the blocks (K8)
    }

    fn control(&self) -> Option<Handle> {
        self.control
    }

    /// An `options` message at run time (device-idle-2): init passing on
    /// a power profile's choice - `nvme.apst=` as on the command line.
    /// A line only when something changed; a word not known is said and
    /// ignored, as at the start; a message without `nvme.apst=` leaves
    /// APST alone.
    fn control_message(&mut self, message: &[u8]) {
        let Some(words) = devices::options_words(message) else { return };
        let option = nvme::apst_option(words);
        if let nvme::ApstOption::Unknown(word) = option {
            println!("[nvme] APST: \"nvme.apst={word}\" is not known (off, force, or the longest wake in microseconds) - ignored");
        }
        let Some(target) = nvme::apst_target(option, self.apst_quirk) else { return };
        match self.disk.set_apst(target) {
            Ok(nvme::ApstChange::Unchanged) => {}
            Ok(nvme::ApstChange::On(table)) => println!("[nvme] APST now: {}", nvme::ApstWords(&table, self.disk.controller.power_state_count)),
            Ok(nvme::ApstChange::Off) => println!("[nvme] APST now off"),
            Ok(nvme::ApstChange::NoneWithin(latency)) => println!("[nvme] APST now off: no idle state wakes within {}", nvme::Wake(latency)),
            Err(why) => println!("[nvme] APST: {why} - left as it was"),
        }
    }

    fn read_only(&self) -> bool {
        false // a write-protected namespace refuses each write itself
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

    /// One command, sent - or, for part of a 4 KiB block, the whole
    /// transfer now, its answer given by `finished` like the others'.
    fn start(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> u8 {
        let what = if write { "write" } else { "read" };
        if self.disk.one_command(sector, count) {
            return match self.disk.begin(slot, write, sector, count) {
                Ok(()) => block::OK,
                Err(failure) => status(what, sector, count, Err(failure)),
            };
        }
        let result = status(what, sector, count, self.disk.transfer_in(slot, write, sector, count));
        match self.done.iter_mut().find(|d| d.is_none()) {
            Some(free) => {
                *free = Some((slot, result));
                block::OK
            }
            None => result, // cannot be: a slot each, DEPTH_MAX of them
        }
    }

    fn direct(&self) -> Option<Handle> {
        self.direct
    }

    /// j115-commit-2: every NVMe controller takes a Write with FUA (CDW12
    /// bit 30) - the file service's commit then needs no FLUSH after it.
    fn fua(&self) -> bool {
        true
    }

    /// As `start`, a write with FUA: one command, or the whole transfer
    /// now (part of a block, or more than a command moves), each of its
    /// write commands with FUA.
    fn start_fua(&mut self, slot: usize, sector: u64, count: u32) -> u8 {
        if self.disk.one_command(sector, count) {
            return match self.disk.begin_fua(slot, sector, count) {
                Ok(()) => block::OK,
                Err(failure) => status("write", sector, count, Err(failure)),
            };
        }
        let result = status("write", sector, count, self.disk.transfer_fua_in(slot, sector, count));
        match self.done.iter_mut().find(|d| d.is_none()) {
            Some(free) => {
                *free = Some((slot, result));
                block::OK
            }
            None => result, // cannot be: a slot each, DEPTH_MAX of them
        }
    }

    fn start_fua_at(&mut self, slot: usize, sector: u64, count: u32, at: u64) -> Option<u8> {
        if !self.disk.one_command(sector, count) {
            return None;
        }
        Some(match self.disk.begin_fua_at(slot, sector, count, at) {
            Ok(()) => block::OK,
            Err(failure) => status("write", sector, count, Err(failure)),
        })
    }

    /// K80: one command on the client's memory; a transfer of part of a
    /// block (done in pieces through the slot) is not.
    fn start_at(&mut self, slot: usize, write: bool, sector: u64, count: u32, at: u64) -> Option<u8> {
        if !self.disk.one_command(sector, count) {
            return None;
        }
        Some(match self.disk.begin_at(slot, write, sector, count, at) {
            Ok(()) => block::OK,
            Err(failure) => status(if write { "write" } else { "read" }, sector, count, Err(failure)),
        })
    }

    fn finished(&mut self) -> Option<(usize, u8)> {
        if let Some(done) = self.done.iter_mut().find_map(Option::take) {
            return Some(done);
        }
        let (slot, result) = self.disk.poll()?;
        let answer = match result {
            Ok(()) => block::OK,
            Err(failure) => {
                println!("[nvme] the command in flight in slot {slot} failed: {failure:?}");
                block::IO_ERROR
            }
        };
        Some((slot, answer))
    }

    fn interrupt(&self) -> Option<Handle> {
        self.interrupt
    }

    fn more_interrupts(&self) -> &[Handle] {
        &self.more[..self.more_count]
    }

    fn flush(&mut self) -> u8 {
        match self.disk.flush() {
            Ok(()) => block::OK,
            Err(Failure::Status(status)) => {
                println!("[nvme] flush failed: status type {}, code {:#04x}", status >> 8, status & 0xFF);
                block::IO_ERROR
            }
            Err(Failure::TimedOut | Failure::Fatal) => {
                println!("[nvme] flush: no answer - the controller was reset");
                block::IO_ERROR
            }
        }
    }

    /// J117: where the controller takes Dataset Management - its blocks
    /// are the granularity; one range names up to a u32 of them, more
    /// than a request's count of sectors can.
    fn discard_limits(&self) -> Option<(u32, u32)> {
        self.disk.controller.dataset_management.then(|| (self.disk.per_block(), u32::MAX))
    }

    /// block::IDENTITY (installer-gui-1): the controller's model and
    /// serial number, and the namespace's own block size.
    fn identity(&self) -> Option<(&[u8], &[u8], u32)> {
        Some((self.disk.controller.model().as_bytes(), self.disk.controller.serial().as_bytes(), self.disk.namespace.block_size))
    }

    fn discard(&mut self, first: u64, count: u32) -> u8 {
        status("discard", first, count, self.disk.discard(first, count))
    }

    /// K8: a flush, then the controller told the power is going.
    fn shut_down(&mut self) -> u8 {
        match self.disk.shut_down() {
            Ok(()) => {
                println!("[nvme] shut down: the controller has saved its state");
                // The doorbells' count (K281, small-power-1): the shadow
                // doorbells' saving, said once at the end.
                println!("[nvme] {}", self.disk.rings);
                block::OK
            }
            Err(why) => {
                println!("[nvme] shutting down: {why}");
                block::IO_ERROR
            }
        }
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[nvme] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>, device: Handle, options: &str) -> Result<Nvme, i64> {
    let is_nvme = (info.class, info.subclass, info.interface) == (nvme::CLASS, nvme::SUBCLASS, nvme::INTERFACE);
    // Where the registers begin in the mapping, and whether they all
    // fit in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    if !is_nvme || !info.registers_in_memory() || !fits || (info.dma_size as usize) < layout::needed_for(1) {
        println!("[nvme] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the controller's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    let mut bus = Registers { base, size, interrupt, more: [0; nvme::QUEUES_MAX - 1], more_count: 0 };

    // The doorbells of the queue pairs must be in what the kernel gave:
    // it keeps the MSI-X table, which may follow them in the same BAR.
    // As many queues as have room, and (with MSI-X) an entry each (K79).
    let stride = reg::doorbell_stride(bus.read64(reg::CAP));
    let fits = |queues: usize| reg::cq_head(usize::from(nvme::IO_QUEUE) + queues - 1, stride) + 4 <= size;
    if !fits(1) {
        println!("[nvme] the doorbells ({stride} bytes apart) are past the {size:#x} bytes of registers given");
        return Err(5);
    }
    let mut queues = 1;
    if info.msix {
        while queues < nvme::QUEUES_MAX && fits(queues + 1) {
            match taaj::device::interrupt_entry(device, queues as u16) {
                Ok(line) => {
                    bus.more[queues - 1] = line;
                    queues += 1;
                }
                Err(_) => break, // its table has no more entries, or the kernel no lines
            }
        }
        bus.more_count = queues - 1;
    }
    let (more, more_count) = (bus.more, bus.more_count);

    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    // All of it (K10): the more slots it holds, the more commands in
    // flight at once.
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    let vectors = if interrupt.is_some() { queues } else { 0 };
    let mut disk = nvme::Disk::start_queues(bus, dma, vectors, queues).map_err(|why| {
        println!("[nvme] the controller would not start: {why}");
        5
    })?;
    if disk.sectors_max() < block::SECTORS_MAX {
        println!("[nvme] the disk cannot move {} sectors at once", block::SECTORS_MAX);
        return Err(5);
    }
    let (major, minor) = disk.version;
    let sectors = disk.sectors();
    println!(
        "[nvme] NVMe {major}.{minor} controller at {:02x}:{:02x}.{}: {}; namespace {}, {} sectors ({} MiB), blocks of {} bytes, {} KiB a command, {} at once in {} queue(s), {}",
        info.bus,
        info.device,
        info.function,
        disk.controller.model(),
        disk.namespace.id,
        sectors,
        sectors / 2048,
        disk.namespace.block_size,
        disk.sectors_per_command() / 2,
        disk.depth().min(DEPTH_MAX),
        disk.queues(),
        match (info.msix, info.msi, interrupt.is_some()) {
            (true, ..) => "MSI-X interrupts",
            (_, true, _) => "MSI interrupts",
            (.., true) => "its pin's interrupts (wired)",
            _ => "polled",
        }
    );
    // How its I/O queues' doorbells are rung (doorbell-2, K281): a line
    // of its own - the start line above is matched whole by the tests.
    println!("[nvme] {}", match disk.doorbells {
        nvme::Doorbells::Shadow => "shadow doorbells: the I/O queues' tails and heads in memory, the registers rung only when the controller asks (Doorbell Buffer Config)",
        nvme::Doorbells::NotOffered => "no shadow doorbells offered by the controller: every doorbell a register",
        nvme::Doorbells::NoRoom => "no room for shadow doorbells (the DMA memory, or doorbells too far apart): every doorbell a register",
        nvme::Doorbells::Refused => "the controller refused the doorbell buffers: every doorbell a register",
    });
    // Its idle power states (nvme-apst-1, K83): the controller goes to
    // them by itself when idle, if it offers APST - a laptop SSD saves
    // most of its idle power so. QEMU's offers none.
    //
    // It has never run on a real drive here, and some drives hang with
    // it: `nvme.apst=off` on the kernel's command line turns it off, and
    // the drives Linux knows to fail (`nvme::APST_QUIRKS`) get it without
    // their deepest state, or not at all. The log says which applied.
    let option = nvme::apst_option(options);
    if let nvme::ApstOption::Unknown(word) = option {
        println!("[nvme] APST: \"nvme.apst={word}\" is not known (off, force, or the longest wake in microseconds) - ignored");
    }
    // The machine's names, forwarded by init (dmi-quirks-1): some
    // quirks hold only on one machine.
    let names = devices::DMI_KEYS.map(|(key, _)| devices::dmi_value(options, key));
    let dmi = nvme::Dmi { sys_vendor: &names[0], product_name: &names[1], board_vendor: &names[2], board_name: &names[3] };
    let quirk = nvme::apst_quirk(info.vendor_id, info.device_id, disk.controller.vendor, disk.controller.model(), &dmi);
    let no_deepest = match nvme::apst_plan(option, quirk) {
        nvme::ApstPlan::OffByOption => {
            println!("[nvme] APST: off (nvme.apst=off or 0 on the command line)");
            None
        }
        nvme::ApstPlan::OffByQuirk(q) => {
            println!("[nvme] APST: off - the {} is known to fail with it (Linux's quirk list); nvme.apst=force turns it on", q.name);
            None
        }
        nvme::ApstPlan::On { no_deepest, forced } => {
            if let Some(q) = forced {
                println!("[nvme] APST: forced on (nvme.apst=force), though the {} is known to fail with it", q.name);
            }
            if let Some(q) = no_deepest {
                println!("[nvme] APST: the deepest power state left out - the {} drops off the bus from it (Linux's quirk list)", q.name);
            }
            Some(no_deepest.is_some())
        }
    };
    // The longest wake allowed: Linux's 100 ms, or the option's own
    // (device-idle-1: a power profile's choice).
    let latency = nvme::apst_latency(option);
    match no_deepest.map(|no_deepest| disk.enable_apst(latency, no_deepest)) {
        None => {}
        Some(Ok(Some(table))) => println!("[nvme] APST: {}", nvme::ApstWords(&table, disk.controller.power_state_count)),
        Some(Ok(None)) if disk.controller.apst => println!("[nvme] APST: no idle state wakes within {}: not used", nvme::Wake(latency)),
        Some(Ok(None)) => println!("[nvme] APST: not offered by the controller ({} power state(s))", disk.controller.power_state_count),
        Some(Err(why)) => println!("[nvme] APST: {why} - the disk works without"),
    }
    // J117: a line of its own, for the discard test - the line above
    // is matched by other tests as it is.
    if disk.controller.dataset_management {
        println!("[nvme] takes discards: Dataset Management, in blocks of {} bytes", disk.namespace.block_size);
    }
    // Queues the controller did not allow: their lines stay unused.
    let more_count = more_count.min(disk.queues() - 1);
    Ok(Nvme { disk, interrupt, more, more_count, done: [None; DEPTH_MAX], direct: None, control: None, apst_quirk: quirk })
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
        println!("[nvme] started without its device");
        return 1;
    };

    // Its options from the kernel's command line, if there are any
    // (nvme-apst-1: `nvme.apst=off|force`), come first; then the
    // description.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut options = [0u8; abi::MESSAGE_MAX as usize];
    let mut options_len = 0;
    let described = loop {
        match taaj::receive(device, &mut message, &mut []) {
            Ok((n, _)) if devices::options_words(&message[..n]).is_some() => {
                options[..n].copy_from_slice(&message[..n]);
                options_len = n;
            }
            Ok((n, _)) => break &message[..n],
            Err(_) => break &[][..],
        }
    };
    let options = devices::options_words(&options[..options_len]).unwrap_or("");
    let Some(mut info) = PciDeviceInfo::from_bytes(described) else {
        println!("[nvme] no usable device description");
        return 2;
    };
    // An NVMe controller: its registers in BAR 0, MSI-X if it has it,
    // else MSI, else its pin (K14: where init told the kernel the
    // firmware's `_PRT` says it arrives), else none. A pin is level and
    // may be shared: the controller holds it up while a completion
    // queue has entries past its head, and the doorbell this driver
    // rings for what it took lets it down; a wake that was another
    // device's finds no new entry and costs one look.
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSIX, abi::device::MSI, abi::device::WIRED], "nvme") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[nvme] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let mut nvme = match start(&info, registers, dma, interrupt, handle, options) {
        Ok(nvme) => nvme,
        Err(code) => return code,
    };
    nvme.direct = taaj::device::coherent(handle).then_some(handle);
    // device-idle-2: init's channel stays open after the description -
    // a power profile's change comes on it as an `options` message.
    nvme.control = Some(device);
    block_service::serve_queued(&mut nvme, "nvme", writers, readers)
}
