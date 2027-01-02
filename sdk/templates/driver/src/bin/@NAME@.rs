//! @NAME@ - a TheTaaJ packaged driver, made by `taaj-sdk driver new`:
//! QEMU's virtio entropy source (virtio-rng-pci). It serves one request,
//! READ n (op 0x10, n from 1 to 240): n bytes of the device's entropy.
//!
//! The shape every DDK driver has (docs/ddk.md in the SDK):
//! 1. `Device::take()`: the device, its DMA memory and its clients'
//!    requests, from the packaged drivers' manager;
//! 2. the device set up - here `ddk::virtio::Pci::start`, one queue;
//! 3. a loop: a request, the device asked, its answer - each request
//!    answered exactly once, within the declaration's timeout, whatever
//!    the device does (it may lie: `taaj-sdk driver test` makes it);
//! 4. the device reached only through the DDK's `Registers`,
//!    `Interrupt` and `Dma` - never a mapping or a system call of the
//!    driver's own.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use taaj_ddk::protocol as ddk;
use taaj_ddk::rt::{println, ticks};
use taaj_ddk::virtio::{Pci, Queue, QueueAt};
use taaj_ddk::{Device, Interrupt, Waited};

taaj_ddk::rt::program!(main);

/// READ n: its op, the first a driver may have.
const READ: u8 = ddk::DRIVER_OPS;
const READ_MAX: usize = 240;
/// The queue's rings at the start of the DMA memory; the buffer after.
const QUEUE_ROOM: usize = 8192;
const BUFFER: usize = QUEUE_ROOM;
/// How long to wait before trying a device that would not start again.
const RETRY_TICKS: u64 = 100;

struct Driver {
    device: Device,
    pci: Pci,
    /// None while the device would not start again (it is gone, or
    /// broken): requests are answered DEVICE_GONE meanwhile.
    queue: Option<Queue>,
    interrupt: Interrupt,
    /// Each descriptor's request with the device: the bytes it asked for.
    pending: Vec<Option<usize>>,
    tried_at: u64,
}

fn main() -> i64 {
    let mut device = match Device::take() {
        Ok(device) => device,
        Err(why) => {
            println!("[@NAME@] {why}");
            return 1;
        }
    };
    let Some(mut requests) = device.requests() else { return 1 };
    if device.dma().size() < BUFFER + READ_MAX {
        println!("[@NAME@] too little DMA memory ({} bytes)", device.dma().size());
        return 1;
    }
    let (pci, queues, interrupt) = match Pci::start(&mut device, 0, &[QueueAt { index: 0, offset: 0, room: QUEUE_ROOM }]) {
        Ok(started) => started,
        Err(why) => {
            println!("[@NAME@] the device would not start: {why}");
            return taaj_ddk::EXIT_DEVICE_BROKEN;
        }
    };
    let Some(interrupt) = interrupt else {
        println!("[@NAME@] the device has no MSI or MSI-X");
        return 1;
    };
    let queue = queues.into_iter().next();
    let size = queue.as_ref().map_or(0, |queue| usize::from(queue.size()));
    let info = *device.info();
    println!("[@NAME@] ready: {:02x}:{:02x}.{}, a queue of {size}", info.bus, info.device, info.function);
    // One slot per descriptor of this queue; `reset` gets the same size
    // back (the same device, the same room) - a driver whose queues may
    // change size on a restart must size this again there.
    let mut driver = Driver { device, pci, queue, interrupt, pending: vec![None; size], tried_at: 0 };
    loop {
        // None with no deadline: the wait itself failed - not a loop to
        // spin in; the manager starts a new copy.
        let Some(request) = requests.next(u64::MAX) else { return 1 };
        let wanted = request.payload.first().copied().map_or(0, usize::from);
        if request.op != READ {
            request.reply(ddk::UNSUPPORTED, &[]);
        } else if wanted == 0 || wanted > READ_MAX {
            request.reply(ddk::BAD_REQUEST, &[]);
        } else {
            match driver.read(wanted) {
                Ok(bytes) => request.reply(ddk::OK, &bytes),
                Err(status) => {
                    request.reply(status, &[]);
                    driver.reset();
                }
            }
        }
    }
}

impl Driver {
    /// `wanted` bytes of entropy, or the status that says why not.
    fn read(&mut self, wanted: usize) -> Result<Vec<u8>, u8> {
        if self.queue.is_none() {
            self.reset();
        }
        let Some(queue) = self.queue.as_mut() else { return Err(ddk::DEVICE_GONE) };
        let address = self.device.dma().device_address(BUFFER).ok_or(ddk::DEVICE_GONE)?;
        let buffer = taaj_ddk::virtio::Buffer { physical: address, length: wanted as u32, device_writes: true };
        let id = queue.submit(&[buffer]).ok_or(ddk::DEVICE_LIED)?;
        self.pending[usize::from(id)] = Some(wanted);
        queue.notify();
        let deadline = ticks() + self.device.timeout();
        loop {
            // Never past the deadline, however often the interrupt fires.
            if ticks() >= deadline {
                return Err(ddk::DEVICE_HUNG);
            }
            let taken = queue.take_used();
            if let Some((used, written)) = taken {
                let Some(asked) = self.pending[used as usize].take() else { continue };
                let mut bytes = vec![0u8; (written as usize).min(asked)];
                self.device.dma().read(BUFFER, &mut bytes);
                return Ok(bytes);
            }
            if queue.broken() {
                return Err(ddk::DEVICE_LIED);
            }
            if self.pci.needs_reset() {
                return Err(ddk::DEVICE_GONE);
            }
            if self.interrupt.wait(deadline) == Waited::TimedOut {
                return Err(ddk::DEVICE_HUNG);
            }
        }
    }

    /// The device reset and set up again (after a timeout, a lie, or a
    /// device gone): at most once a second while it will not start.
    fn reset(&mut self) {
        let now = ticks();
        if self.queue.is_none() && now < self.tried_at + RETRY_TICKS {
            return;
        }
        self.tried_at = now;
        self.pending.iter_mut().for_each(|slot| *slot = None);
        self.queue = match self.pci.restart(self.device.dma()) {
            Ok(queues) => queues.into_iter().next(),
            Err(why) => {
                println!("[@NAME@] the device would not start again: {why}");
                None
            }
        };
    }
}
