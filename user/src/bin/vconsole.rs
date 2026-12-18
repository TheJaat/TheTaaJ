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

#![no_std]
#![no_main]

extern crate alloc;

use abi::{MmioDeviceInfo, PciDeviceInfo};
use taaj::{println, Handle};
use virtio::console::{Slots, QUEUE_TRANSMIT, SLOTS, SLOT_SIZE};
use virtio::modern::{self, Given, Mapped, Registers, Wanted};
use virtio::{mmio, Buffer, Layout, Queue};

taaj::program!(main);

/// The transmit queue's room: two pages, as gpu's.
const QUEUE_AREA: u64 = 2 * 4096;
/// All the DMA memory it uses (devices::DRIVERS' `vconsole`).
const DMA_NEEDED: u64 = QUEUE_AREA + (SLOTS * SLOT_SIZE) as u64;

/// How the device is told of new buffers.
enum Notify {
    /// The transmit queue's notify register, inside the BAR.
    Pci(*mut u16),
    /// The MMIO registers' QUEUE_NOTIFY.
    Mmio(modern::Mmio<Mapped>),
}

struct Console {
    queue: Queue,
    notify: Notify,
    slots: Slots,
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
        }
        // virtio-used-1: what the device gave back, checked.
        taaj::device::check_queue("vconsole", "transmit", &self.queue);
    }

    /// `bytes` (at most SLOT_SIZE) into a free buffer and the queue; the
    /// device is told later (`notify`), once for the batch. False if no
    /// buffer came free in three seconds: the bytes are dropped.
    fn put(&mut self, bytes: &[u8]) -> bool {
        let bytes = &bytes[..bytes.len().min(SLOT_SIZE)];
        if bytes.is_empty() {
            return true;
        }
        let started = taaj::ticks();
        let slot = loop {
            self.reclaim();
            if let Some(slot) = self.slots.free() {
                break slot;
            }
            // All held: what is queued told to the device, then waited for.
            self.notify();
            if taaj::ticks() - started > 300 {
                self.dropped += 1;
                return false;
            }
            taaj::yield_now();
        };
        // SAFETY: slot `slot`'s SLOT_SIZE bytes of the DMA memory, which
        // the device does not hold (`Slots` says it is free).
        unsafe { self.buffers.add(slot * SLOT_SIZE).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        let buffer = Buffer { physical: self.buffers_physical + (slot * SLOT_SIZE) as u64, length: bytes.len() as u32, device_writes: false };
        match self.queue.submit(&[buffer]) {
            Some(head) => {
                self.slots.given(slot, head);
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
        match &mut self.notify {
            // SAFETY: the transmit queue's notify register, inside the
            // BAR (`start_pci` checked).
            Notify::Pci(register) => unsafe { register.write_volatile(QUEUE_TRANSMIT) },
            Notify::Mmio(registers) => registers.0.write32(mmio::QUEUE_NOTIFY, u32::from(QUEUE_TRANSMIT)),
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
fn console(memory: *mut u8, physical: u64, given: &Given, notify: Notify) -> Result<Console, &'static str> {
    if usize::from(given.layout.size) < SLOTS {
        return Err("a transmit queue smaller than its buffers");
    }
    Ok(Console {
        // SAFETY: the queue's place, zeroed by `wanted`, at the address
        // the device was given.
        queue: unsafe { Queue::modern(memory, given.layout) },
        notify,
        slots: Slots::new(),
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
    let common = unsafe { Mapped::new(bar.add(common.offset as usize), common.length) };
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    // No features: one port, no size, no emergency write.
    modern::start(&mut modern::Pci(common), 0, &[wanted(memory, info.dma_physical)], &mut given)?;
    let notify = u64::from(given[0].notify_off) * u64::from(structures.notify_multiplier);
    if u64::from(structures.notify.offset) + notify + 2 > size || notify + 2 > u64::from(structures.notify.length) {
        return Err("its queue's notify register is outside the notify area");
    }
    // SAFETY: inside the BAR (just checked), 2-aligned.
    let register = unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() };
    console(memory, info.dma_physical, &given[0], Notify::Pci(register))
}

/// AArch64's `virtio-serial-device` started (modern interface only).
fn start_mmio(device: Handle, info: MmioDeviceInfo, dma: Handle) -> Result<Console, &'static str> {
    let (registers, interrupt) = taaj::device::claim_mmio(device, &info, "vconsole").map_err(|_| "its registers could not be had")?;
    // No interrupt is used (see the top).
    if let Some(line) = interrupt {
        let _ = taaj::close(line);
    }
    let end = info.offset_in_page() as u64 + u64::from(info.registers_size);
    let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
    if info.dma_size < DMA_NEEDED || u64::from(info.registers_size) < u64::from(mmio::CONFIG) || !fits {
        return Err("no usable device description");
    }
    let page = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let memory = taaj::memory_map(dma, true).map_err(|_| "its DMA memory cannot be mapped")?;
    // SAFETY: the registers' page is mapped and reaches `end` (checked
    // above); `Mapped` keeps every access inside.
    let mut place = modern::Mmio(unsafe { Mapped::new(page.add(info.offset_in_page()), info.registers_size) });
    if place.0.read32(mmio::MAGIC) != mmio::MAGIC_VALUE || place.0.read32(mmio::DEVICE_ID) != mmio::DEVICE_CONSOLE {
        return Err("these are not a virtio console's registers");
    }
    if place.0.read32(mmio::VERSION) != 2 {
        return Err("the legacy interface: this driver speaks the modern one");
    }
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    modern::start(&mut place, 0, &[wanted(memory, info.dma_physical)], &mut given)?;
    console(memory, info.dma_physical, &given[0], Notify::Mmio(place))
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
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut said_dropped = 0;
    loop {
        // One message waited for, then every one already there: a batch,
        // told to the device once.
        let mut wait = true;
        loop {
            if !wait && !matches!(taaj::poll(&[writes]), Ok(Some(_))) {
                break;
            }
            let (n, count) = match taaj::receive(writes, &mut message, &mut handles) {
                Ok(got) => got,
                // Its writer gone: nothing more will come.
                Err(taaj::Error::PeerClosed) => {
                    console.notify();
                    return 0;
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
            console.put(&message[..n]);
            wait = false;
        }
        console.notify();
        if console.dropped != said_dropped {
            said_dropped = console.dropped;
            println!("[vconsole] {said_dropped} messages dropped: the device held every buffer for three seconds");
        }
    }
}
