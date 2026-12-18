//! vconsole - the driver of a virtio console (K280): where the system's
//! log is written under a hypervisor.
//!
//! On COM1 every byte is a VM exit - about 9 µs under nested KVM, so a
//! program's start, with its two log lines, cost ~0.9 ms of CPU in the
//! serial port's interrupt (vconsole-2's journal). Here a whole message
//! goes in one buffer, and a batch of messages costs one notify: one
//! exit for many lines. The kernel keeps COM1 for its early lines and a
//! stop; the log service writes everything else here (K280's design,
//! `docs/items/mak-wsl.md`).
//!
//! Startup handles, from init:
//!   1  the device's handle (K75: its registers asked of it)
//!   2  its DMA memory: the transmit queue in its first QUEUE_AREA
//!      bytes, then SLOTS buffers of SLOT_SIZE (`virtio::console`)
//!   3  its description (abi::PciDeviceInfo), one message
//!   4  the writes: each message's bytes are written as they are, in the
//!      order they came. Handles sent with them are closed.
//!
//! Only the device's output is used: queue 1 of the one port (no
//! MULTIPORT), its input left without buffers. No interrupt is asked
//! for: the host takes what it is given at once, so a buffer given back
//! is found free at the next write; only when all are held does the
//! driver wait for one, polling, for at most three seconds.

#![no_std]
#![no_main]

extern crate alloc;

use abi::PciDeviceInfo;
use taaj::{println, Handle};
use virtio::console::{Slots, QUEUE_TRANSMIT, SLOTS, SLOT_SIZE};
use virtio::modern::{self, Given, Mapped, Structures, Wanted};
use virtio::{Buffer, Layout, Queue};

taaj::program!(main);

/// The transmit queue's room: two pages, as gpu's.
const QUEUE_AREA: u64 = 2 * 4096;
/// All the DMA memory it uses (devices::DRIVERS' `vconsole`).
const DMA_NEEDED: u64 = QUEUE_AREA + (SLOTS * SLOT_SIZE) as u64;

struct Console {
    queue: Queue,
    notify: *mut u16,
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
            // The queue has at least SLOTS descriptors (`start`), one a
            // slot: never full while a slot is free.
            None => {
                self.dropped += 1;
                false
            }
        }
    }

    fn notify(&mut self) {
        // SAFETY: the transmit queue's notify register, inside the BAR
        // (`start` checked).
        unsafe { self.notify.write_volatile(QUEUE_TRANSMIT) };
    }
}

/// The device started: its transmit queue at the start of the DMA
/// memory, the buffers after it.
fn start(info: &PciDeviceInfo, structures: &Structures, registers: Handle, dma: Handle) -> Result<Console, &'static str> {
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
    let common = (u64::from(structures.common.offset) + u64::from(structures.common.length) <= size && structures.common.offset.is_multiple_of(8))
        // SAFETY: inside the BAR (just checked), aligned.
        .then(|| unsafe { Mapped::new(bar.add(structures.common.offset as usize), structures.common.length) })
        .ok_or("its structures are not inside its BAR")?;
    // SAFETY: the queue's area, the start of the DMA memory, not yet the
    // device's.
    unsafe { memory.write_bytes(0, QUEUE_AREA as usize) };
    let wanted = Wanted { index: QUEUE_TRANSMIT, physical: info.dma_physical, room: QUEUE_AREA as usize, vector: None };
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    // No features: one port, no size, no emergency write.
    modern::start(&mut modern::Pci(common), 0, &[wanted], &mut given)?;
    if usize::from(given[0].layout.size) < SLOTS {
        return Err("a transmit queue smaller than its buffers");
    }
    let notify = u64::from(given[0].notify_off) * u64::from(structures.notify_multiplier);
    if u64::from(structures.notify.offset) + notify + 2 > size || notify + 2 > u64::from(structures.notify.length) {
        return Err("its queue's notify register is outside the notify area");
    }
    // SAFETY: inside the BAR (just checked), 2-aligned.
    let notify = unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() };
    // SAFETY: the queue's place, zeroed above, at the address the device
    // was given.
    let queue = unsafe { Queue::modern(memory, given[0].layout) };
    Ok(Console {
        queue,
        notify,
        slots: Slots::new(),
        // SAFETY: inside the DMA memory (DMA_NEEDED checked).
        buffers: unsafe { memory.add(QUEUE_AREA as usize) },
        buffers_physical: info.dma_physical + QUEUE_AREA,
        dropped: 0,
    })
}

fn main() -> i64 {
    let (Some(device), Some(dma), Some(described), Some(writes)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[vconsole] started without its handles");
        return 1;
    };
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let Some(mut info) = taaj::receive(described, &mut message, &mut []).ok().and_then(|(n, _)| PciDeviceInfo::from_bytes(&message[..n])) else {
        println!("[vconsole] no description of its device");
        return 2;
    };
    let read = |at: u8| taaj::device::config_read(device, u64::from(at), 1).map_or(0, |byte| byte as u8);
    let structures = match modern::structures(read) {
        Ok(found) if found.main_bar().is_some() => found,
        _ => {
            println!("[vconsole] not a virtio device with its structures in one BAR");
            return 2;
        }
    };
    let bar = structures.main_bar().unwrap_or(0);
    // No interrupt (see the top): only the registers.
    let registers = match taaj::device::claim_pci(device, &mut info, u64::from(bar), &[], "vconsole") {
        Ok((registers, _)) => registers,
        Err(error) => {
            println!("[vconsole] the device's registers: {error:?}");
            return 2;
        }
    };
    let mut console = match start(&info, &structures, registers, dma) {
        Ok(console) => console,
        Err(why) => {
            println!("[vconsole] the device would not start: {why}");
            return 3;
        }
    };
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
