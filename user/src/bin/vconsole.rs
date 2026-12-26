//! vconsole - the driver of a virtio console (K280): where the system's
//! log is written under a hypervisor.
//!
//! On COM1 every byte is a VM exit - about 9 µs under nested KVM. And
//! the port's transmit interrupt, on CPU 0, writes the whole queue at
//! that rate inside whatever runs there: in a loop of program starts
//! init spent ~0.5 ms in each of its log lines, a quarter of a CPU, and
//! a program's exit ~0.4 ms in its one line (vconsole-2's journal).
//! Here a whole message goes in one buffer, and a batch of messages
//! costs one notify: one exit for many lines. The kernel keeps COM1 for
//! its early lines and a stop; the log service writes everything else
//! here, once this driver says it is ready (CONSOLE_HANDOVER, K280's
//! design in `docs/items/mak-wsl.md`).
//!
//! A service (vconsole.service), so that init starts it again after a
//! resume - the device set up again by the boot that restored the image
//! (power-5: every driver granted DMA memory is restarted) - and sends
//! its description again each time.
//!
//! Startup handles, from init (vconsole.service's grants, in order):
//!   1  the device's handle (K75: its registers asked of it)
//!   2  its DMA memory: the transmit queue in its first QUEUE_AREA
//!      bytes, then SLOTS buffers of SLOT_SIZE (`virtio::console`)
//!   3  its description, one message: an abi::PciDeviceInfo (the PC's
//!      `virtio-serial-pci`) or an abi::MmioDeviceInfo (AArch64's
//!      `virtio-serial-device`)
//!   4  the log service's channel: "ready" is sent on it once the device
//!      works, and again whenever the log service asks
//!      (`virtio::console::ASK`); every other message received is
//!      written as it is, in the order it came. Handles sent with them
//!      are closed.
//!
//! Only the device's output is used: queue 1 of the one port (no
//! MULTIPORT), its input left without buffers. No interrupt is asked
//! for: the host takes what it is given at once, so a buffer given back
//! is found free at the next write; only when all are held does the
//! driver wait for one, polling, for at most three seconds.
//!
//! A device reset under it (suspend-lines-1): QEMU's PC resets every
//! device when it wakes from S3 (`system_wakeup`), and init restarts this
//! driver only once power has told it of the wake - a few milliseconds
//! later. In between, the log service went on sending, this driver put
//! the batches in a queue the reset device no longer had, and they were
//! gone: the kernel's `[acpi] suspend: awake after` and power's wake
//! lines never reached the host's log (suspend64-test, full-1222), though
//! they were in the system log. So before each batch and after its
//! notify, the device's status is read (one register): found without
//! DRIVER_OK, the device is set up again in place - the same queue
//! memory, zeroed - and every buffer it had not given back is given
//! again, in the order first given. And SIGTERM - init stopping it at
//! the resume - is caught and seen only between batches, so a batch
//! received is written before the process ends (`finish`).

#![no_std]
#![no_main]

extern crate alloc;

use abi::{MmioDeviceInfo, PciDeviceInfo};
use taaj::{println, Handle};
use virtio::console::{Slots, Taken, QUEUE_TRANSMIT, SLOTS, SLOT_SIZE};
use virtio::modern::{self, Given, Mapped, Registers, Wanted};
use virtio::{legacy, mmio, Buffer, Layout, Queue};

taaj::program!(main);

/// The transmit queue's room: two pages, as gpu's.
const QUEUE_AREA: u64 = 2 * 4096;
/// All the DMA memory it uses (devices::DRIVERS' `vconsole`).
const DMA_NEEDED: u64 = QUEUE_AREA + (SLOTS * SLOT_SIZE) as u64;

/// The device's registers: how it is told of new buffers, and its
/// status, read to see a reset (and to set it up again).
enum Device {
    /// The common configuration, and the transmit queue's notify
    /// register, both inside the BAR.
    Pci { common: modern::Pci<Mapped>, notify: *mut u16 },
    /// The MMIO registers: QUEUE_NOTIFY and the status among them.
    Mmio(modern::Mmio<Mapped>),
}

impl Device {
    fn status(&mut self) -> u8 {
        use modern::Transport;
        match self {
            Device::Pci { common, .. } => common.status(),
            Device::Mmio(registers) => registers.status(),
        }
    }

    /// Set up again (`modern::start`), with the one queue `wanted`.
    fn start(&mut self, wanted: Wanted, given: &mut [Given; 1]) -> Result<u64, &'static str> {
        match self {
            Device::Pci { common, .. } => modern::start(common, 0, &[wanted], given),
            Device::Mmio(registers) => modern::start(registers, 0, &[wanted], given),
        }
    }
}

/// Why this driver gives up on its device.
#[derive(Clone, Copy)]
enum Gone {
    /// It was reset under this driver and would not start again.
    NotAgain(&'static str),
    /// It says it needs a reset (virtio-reset-2): it found an error in
    /// what it was given and stopped its queue. Its status still has
    /// DRIVER_OK, so before this every buffer stayed with it, each
    /// message waited three seconds for one and was dropped, and the
    /// log reached the host no more. Not set up again in place: a
    /// buffer it refused may be among those it holds.
    NeedsReset,
}

impl From<&'static str> for Gone {
    fn from(why: &'static str) -> Gone {
        Gone::NotAgain(why)
    }
}

/// A buffer in the device's queue, not yet given back: kept to give it
/// again if the device is reset before it takes it.
#[derive(Clone, Copy)]
struct Sent {
    head: u16,
    length: usize,
    /// The order it was first given in.
    order: u64,
}

struct Console {
    queue: Queue,
    device: Device,
    slots: Slots,
    /// Each slot's buffer while the device holds it.
    sent: [Option<Sent>; SLOTS],
    given: u64,
    /// The DMA memory (the queue at its start), and where the device
    /// finds it: kept to set the device up again.
    memory: *mut u8,
    physical: u64,
    /// The queue the device was first given: the same wanted again.
    first: Given,
    /// The slots, mapped, and where the device finds them.
    buffers: *mut u8,
    buffers_physical: u64,
    /// Messages dropped because the device held every buffer too long.
    dropped: u64,
}

impl Console {
    /// The buffers the device has given back, free again.
    fn reclaim(&mut self) {
        while let Some((head, _)) = self.queue.take_used() {
            if !self.slots.returned(head) {
                println!("[vconsole] the device gave back a buffer it was not given ({head})");
            }
            for sent in &mut self.sent {
                if sent.is_some_and(|sent| sent.head == head) {
                    *sent = None;
                }
            }
        }
        // virtio-used-1: what the device gave back, checked.
        taaj::device::check_queue("vconsole", "transmit", &self.queue);
    }

    /// `bytes` (at most SLOT_SIZE) into a free buffer and the queue; the
    /// device is told later (`notify`), once for the batch. False if no
    /// buffer came free in `patience` ticks (three seconds, or what is
    /// left of a stop's time): the bytes are dropped.
    fn put(&mut self, bytes: &[u8], patience: u64) -> Result<bool, Gone> {
        let bytes = &bytes[..bytes.len().min(SLOT_SIZE)];
        if bytes.is_empty() {
            return Ok(true);
        }
        let started = taaj::ticks();
        let slot = loop {
            self.reclaim();
            if let Some(slot) = self.slots.free() {
                break slot;
            }
            // All held: what is queued told to the device, then waited for
            // - unless the device was reset, which gives nothing back
            // until it is set up again.
            self.notify();
            self.again_if_reset()?;
            if taaj::ticks() - started > patience {
                self.dropped += 1;
                return Ok(false);
            }
            taaj::yield_now();
        };
        // SAFETY: slot `slot`'s SLOT_SIZE bytes of the DMA memory, which
        // the device does not hold (`Slots` says it is free).
        unsafe { self.buffers.add(slot * SLOT_SIZE).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        let order = self.given;
        self.given += 1;
        Ok(self.submit(slot, bytes.len(), order))
    }

    /// Slot `slot`'s first `length` bytes into the queue.
    fn submit(&mut self, slot: usize, length: usize, order: u64) -> bool {
        let buffer = Buffer { physical: self.buffers_physical + (slot * SLOT_SIZE) as u64, length: length as u32, device_writes: false };
        match self.queue.submit(&[buffer]) {
            Some(head) => {
                self.slots.given(slot, head);
                self.sent[slot] = Some(Sent { head, length, order });
                true
            }
            // The queue has at least SLOTS descriptors (`console`), one
            // a slot: never full while a slot is free.
            None => {
                self.dropped += 1;
                false
            }
        }
    }

    fn notify(&mut self) {
        match &mut self.device {
            // SAFETY: the transmit queue's notify register, inside the
            // BAR (`start_pci` checked).
            Device::Pci { notify, .. } => unsafe { notify.write_volatile(QUEUE_TRANSMIT) },
            Device::Mmio(registers) => registers.0.write32(mmio::QUEUE_NOTIFY, u32::from(QUEUE_TRANSMIT)),
        }
    }

    /// Told to stop (SIGTERM): what the device was given is waited for,
    /// a second at most, before the process ends - its end closes the
    /// device's handle and the kernel turns bus mastering off, so a
    /// buffer the host had not read yet (a notify is taken in its own
    /// time under KVM) would be lost. What logd sent and this driver
    /// never received stays in the channel for the next one - but what
    /// was already waiting when it was told is written first (`stop`).
    /// Waited for until `deadline`.
    fn finish(&mut self, deadline: u64) -> i64 {
        self.notify();
        loop {
            self.reclaim();
            if self.slots.held() == 0 {
                return 0;
            }
            if self.again_if_reset().is_err() || taaj::ticks() > deadline {
                println!("[vconsole] stopping: {} buffers not taken by the device", self.slots.held());
                return 0;
            }
            taaj::yield_now();
        }
    }

    /// If the device was reset under this driver (a wake from S3: see the
    /// top), it is set up again and given every buffer it had not given
    /// back. One register read when it was not: a VM exit under a
    /// hypervisor, two a batch - against the one a batch's notify costs.
    /// The same read says whether it needs a reset (virtio-reset-2).
    fn again_if_reset(&mut self) -> Result<(), Gone> {
        let status = self.device.status();
        if modern::needs_reset(status) {
            return Err(Gone::NeedsReset);
        }
        if status & legacy::DRIVER_OK != 0 {
            return Ok(());
        }
        // What the device gave back before its reset is in the used ring
        // still (memory the reset does not touch): freed first, so that
        // only what it never took is given again.
        self.reclaim();
        let mut held: alloc::vec::Vec<(u64, usize, usize)> =
            self.sent.iter().enumerate().filter_map(|(slot, sent)| sent.map(|sent| (sent.order, slot, sent.length))).collect();
        held.sort_unstable();
        let mut given = [self.first];
        self.device.start(wanted(self.memory, self.physical), &mut given)?;
        // The same queue as at the start, or the notify register and
        // the buffers' room checked then are not this queue's.
        if given[0] != self.first {
            return Err(Gone::NotAgain("the device came back with another transmit queue"));
        }
        // SAFETY: the queue's place, zeroed again by `wanted`, at the
        // address the device was just given.
        self.queue = unsafe { Queue::modern(self.memory, given[0].layout) };
        self.slots = Slots::new();
        self.sent = [None; SLOTS];
        for &(order, slot, length) in &held {
            self.submit(slot, length, order);
        }
        self.notify();
        println!("[vconsole] the device was reset under it (a wake from sleep): set up again, {} buffers it had not taken given again", held.len());
        Ok(())
    }
}

/// How long a stop may take, in ticks: what is waiting written, then
/// what the device was given waited for. A second: init gives a service
/// three (servicefile::STOP_GRACE_DEFAULT) before SIGKILL.
const STOP_TICKS: u64 = 100;

/// Patience for a free buffer outside a stop: three seconds.
const PUT_PATIENCE: u64 = 300;

/// Told to stop, or its writer gone (usb-hotplug-fix-1): every message
/// already in the channel written (`virtio::console::drain`) - logd said
/// each carried once its send was taken, and at a power off there is no
/// next vconsole to take it, so it was lost and the kernel did not write
/// it on COM1 either - then the device given time to take them
/// (`finish`), all within STOP_TICKS. Its exit status.
fn stop(console: &mut Console, writes: Handle, message: &mut [u8], given_up: impl Fn(Gone) -> i64) -> i64 {
    let deadline = taaj::ticks() + STOP_TICKS;
    if let Err(why) = console.again_if_reset() {
        return given_up(why);
    }
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let drained = virtio::console::drain(
        message,
        |into| {
            if !matches!(taaj::poll(&[writes]), Ok(Some(_))) {
                return Taken::Empty;
            }
            match taaj::receive(writes, into, &mut handles) {
                Ok((n, count)) => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                    Taken::Message(n)
                }
                Err(taaj::Error::PeerClosed) => Taken::Closed,
                Err(_) => Taken::Empty,
            }
        },
        |bytes| console.put(bytes, deadline.saturating_sub(taaj::ticks())).map(|_| ()),
        || {
            let _ = taaj::send(writes, virtio::console::READY, &[]);
        },
        || taaj::ticks() > deadline,
    );
    match drained {
        Err(why) => given_up(why),
        Ok(drained) => {
            if drained.cut {
                println!("[vconsole] stopping: {} messages written, the rest left - out of time", drained.written);
            }
            console.finish(deadline)
        }
    }
}

/// The transmit queue wanted at the start of the DMA memory (zeroed
/// here: the device must never see an old ring).
fn wanted(memory: *mut u8, physical: u64) -> Wanted {
    // SAFETY: the queue's area, the start of the DMA memory, mapped and
    // not yet the device's.
    unsafe { memory.write_bytes(0, QUEUE_AREA as usize) };
    Wanted { index: QUEUE_TRANSMIT, physical, room: QUEUE_AREA as usize, vector: None }
}

/// The console, its queue given: the buffers after the queue.
fn console(memory: *mut u8, physical: u64, given: &Given, device: Device) -> Result<Console, &'static str> {
    if usize::from(given.layout.size) < SLOTS {
        return Err("a transmit queue smaller than its buffers");
    }
    Ok(Console {
        // SAFETY: the queue's place, zeroed by `wanted`, at the address
        // the device was given.
        queue: unsafe { Queue::modern(memory, given.layout) },
        device,
        slots: Slots::new(),
        sent: [None; SLOTS],
        given: 0,
        memory,
        physical,
        first: *given,
        // SAFETY: inside the DMA memory (DMA_NEEDED checked by the caller).
        buffers: unsafe { memory.add(QUEUE_AREA as usize) },
        buffers_physical: physical + QUEUE_AREA,
        dropped: 0,
    })
}

/// The PC's `virtio-serial-pci` started (modern interface).
fn start_pci(device: Handle, mut info: PciDeviceInfo, dma: Handle) -> Result<Console, &'static str> {
    let read = |at: u8| taaj::device::config_read(device, u64::from(at), 1).map_or(0, |byte| byte as u8);
    let structures = match modern::structures(read) {
        Ok(found) if found.main_bar().is_some() => found,
        _ => return Err("not a virtio device with its structures in one BAR"),
    };
    // No interrupt (see the top): only the registers.
    let (registers, _) = taaj::device::claim_pci(device, &mut info, u64::from(structures.main_bar().unwrap_or(0)), &[], "vconsole")
        .map_err(|_| "its registers could not be had")?;
    let offset = (info.registers % taaj::page_size()) as usize;
    let mapped = taaj::memory_size(registers).unwrap_or(0);
    let size = info.registers_size.min(mapped.saturating_sub(offset as u64));
    if !info.registers_in_memory() || size == 0 || info.dma_size < DMA_NEEDED {
        return Err("no usable device description");
    }
    let bar = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let memory = taaj::memory_map(dma, true).map_err(|_| "its DMA memory cannot be mapped")?;
    // SAFETY: the mapping holds the BAR from `offset`.
    let bar = unsafe { bar.add(offset) };
    let common = structures.common;
    if u64::from(common.offset) + u64::from(common.length) > size || !common.offset.is_multiple_of(8) {
        return Err("its structures are not inside its BAR");
    }
    // SAFETY: inside the BAR (just checked), aligned.
    let mut common = modern::Pci(unsafe { Mapped::new(bar.add(common.offset as usize), common.length) });
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    // No features: one port, no size, no emergency write.
    modern::start(&mut common, 0, &[wanted(memory, info.dma_physical)], &mut given)?;
    let notify = u64::from(given[0].notify_off) * u64::from(structures.notify_multiplier);
    if u64::from(structures.notify.offset) + notify + 2 > size || notify + 2 > u64::from(structures.notify.length) {
        return Err("its queue's notify register is outside the notify area");
    }
    // SAFETY: inside the BAR (just checked), 2-aligned.
    let register = unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() };
    console(memory, info.dma_physical, &given[0], Device::Pci { common, notify: register })
}

/// AArch64's `virtio-serial-device` started (modern interface only).
fn start_mmio(device: Handle, info: MmioDeviceInfo, dma: Handle) -> Result<Console, &'static str> {
    let (registers, interrupt) = taaj::device::claim_mmio(device, &info, "vconsole").map_err(|_| "its registers could not be had")?;
    // No interrupt is used (see the top).
    if let Some(line) = interrupt {
        let _ = taaj::close(line);
    }
    let end = info.offset_in_page(taaj::page_size()) as u64 + u64::from(info.registers_size);
    let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
    if info.dma_size < DMA_NEEDED || u64::from(info.registers_size) < u64::from(mmio::CONFIG) || !fits {
        return Err("no usable device description");
    }
    let page = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let memory = taaj::memory_map(dma, true).map_err(|_| "its DMA memory cannot be mapped")?;
    // SAFETY: the registers' page is mapped and reaches `end` (checked
    // above); `Mapped` keeps every access inside.
    let mut place = modern::Mmio(unsafe { Mapped::new(page.add(info.offset_in_page(taaj::page_size())), info.registers_size) });
    if place.0.read32(mmio::MAGIC) != mmio::MAGIC_VALUE || place.0.read32(mmio::DEVICE_ID) != mmio::DEVICE_CONSOLE {
        return Err("these are not a virtio console's registers");
    }
    if place.0.read32(mmio::VERSION) != 2 {
        return Err("the legacy interface: this driver speaks the modern one");
    }
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    modern::start(&mut place, 0, &[wanted(memory, info.dma_physical)], &mut given)?;
    console(memory, info.dma_physical, &given[0], Device::Mmio(place))
}

fn main() -> i64 {
    let (Some(device), Some(dma), Some(described), Some(writes)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[vconsole] started without its handles");
        return 1;
    };
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let length = taaj::receive(described, &mut message, &mut []).map_or(0, |(n, _)| n);
    let started = match length {
        PciDeviceInfo::SIZE => PciDeviceInfo::from_bytes(&message[..length]).ok_or("no usable device description").and_then(|info| start_pci(device, info, dma)),
        MmioDeviceInfo::SIZE => MmioDeviceInfo::from_bytes(&message[..length]).ok_or("no usable device description").and_then(|info| start_mmio(device, info, dma)),
        _ => Err("no description of its device"),
    };
    let mut console = match started {
        Ok(console) => console,
        Err(why) => {
            // The log service is not told it is ready: it never takes the
            // console, and COM1 goes on as it was.
            println!("[vconsole] the device would not start: {why}");
            return 3;
        }
    };
    if taaj::send(writes, virtio::console::READY, &[]).is_err() {
        println!("[vconsole] the log service's channel is closed: nothing to write");
        return 0;
    }
    println!("[vconsole] ready: {SLOTS} buffers of {} KiB", SLOT_SIZE / 1024);
    taaj::stop::catch();
    taaj::stop::serve_here();
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut said_dropped = 0;
    // Set up again or not at all: the device's queue cannot be trusted,
    // and init starts a driver that ended again.
    // One that says it needs a reset ends this driver likewise
    // (DEVICE_BROKEN, virtio-reset-2): the next one's start resets it.
    let given_up = |why: Gone| match why {
        Gone::NotAgain(why) => {
            println!("[vconsole] the device was reset and would not start again: {why}");
            3
        }
        Gone::NeedsReset => {
            println!("[vconsole] the device will write nothing more: it says it needs a reset; ending, to be started afresh");
            taaj::device::DEVICE_BROKEN
        }
    };
    loop {
        // One message waited for, then every one already there: a batch,
        // told to the device once.
        let mut wait = true;
        loop {
            if !wait && !matches!(taaj::poll(&[writes]), Ok(Some(_))) {
                break;
            }
            // SIGTERM (init stops this driver at each resume, and at
            // shutdown) is caught and seen only here, between batches: a
            // TERM that ended the process at once lost a batch it had
            // received and not yet written (suspend-lines-1: boot 2 of a
            // run, killed while setting its reset device up again).
            if wait && matches!(taaj::stop::wait(&[writes]), Ok(taaj::stop::Waited::Stop)) {
                return stop(&mut console, writes, &mut message, given_up);
            }
            let (n, count) = match taaj::receive(writes, &mut message, &mut handles) {
                Ok(got) => got,
                // Its writer gone: nothing more will come, and all it sent
                // was received (PeerClosed comes once the channel is
                // empty). What the device was given is waited for, as at
                // a stop.
                Err(taaj::Error::PeerClosed) => {
                    return console.finish(taaj::ticks() + STOP_TICKS);
                }
                Err(_) => break,
            };
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            // A log service started again asks: answered, not written.
            if &message[..n] == virtio::console::ASK {
                let _ = taaj::send(writes, virtio::console::READY, &[]);
                continue;
            }
            // Before the batch's first buffer: a device reset while this
            // waited (the machine slept) is set up again first.
            if wait {
                if let Err(why) = console.again_if_reset() {
                    return given_up(why);
                }
            }
            if let Err(why) = console.put(&message[..n], PUT_PATIENCE) {
                return given_up(why);
            }
            wait = false;
        }
        console.notify();
        // And after: a reset between the check and the notify (the
        // machine slept just then) left the batch in a queue the device
        // no longer had - given again.
        if let Err(why) = console.again_if_reset() {
            return given_up(why);
        }
        if console.dropped != said_dropped {
            said_dropped = console.dropped;
            println!("[vconsole] {said_dropped} messages dropped: the device held every buffer for three seconds");
        }
    }
}
