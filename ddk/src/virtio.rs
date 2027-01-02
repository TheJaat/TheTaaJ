//! A modern virtio PCI device (virtio 1.x, PCI transport), set up through
//! the DDK's own [`Registers`] and [`Dma`] - so the harness's lies reach
//! it - with the `virtio` crate's queue, which checks what the device
//! gives back: a used entry naming a descriptor that is not with the
//! device is skipped, a length past what the buffer holds is cut to it,
//! a used index more than a ring ahead breaks the queue (`broken`), and
//! each is counted (`lies`).
//!
//! The device must be given `disable-legacy=on,iommu_platform=on` (QEMU):
//! the modern interface, and its DMA through the IOMMU.

use crate::{Device, Dma, Interrupt, Registers};
use alloc::vec::Vec;
use virtio::modern::{self, Given, Wanted};
pub use virtio::{Buffer, Layout};

/// One queue wanted: its index, and where its rings go in the DMA memory
/// (`offset`, page-aligned, and `room` bytes: its size is the most that
/// fits, up to what the device offers).
#[derive(Debug, Clone, Copy)]
pub struct QueueAt {
    pub index: u16,
    pub offset: usize,
    pub room: usize,
}

/// The device set up: its common configuration, its notify area, its
/// own configuration (if it has one), and what it was set up with - to
/// set it up again after a reset ([`Pci::restart`]).
pub struct Pci {
    common: modern::Pci<Registers>,
    notify: Registers,
    multiplier: u32,
    config: Option<Registers>,
    features: u64,
    wanted: Vec<QueueAt>,
    accepted: u64,
    msix: bool,
    dma_base: *mut u8,
    dma_physical: u64,
}

/// A queue: the `virtio` crate's, and its doorbell.
pub struct Queue {
    inner: virtio::Queue,
    doorbell: Registers,
    index: u16,
}

impl Queue {
    /// Offers the device one request of `buffers` (their device addresses
    /// from [`Dma::device_address`]); its id, or None if the queue is
    /// full or a buffer is empty. Then [`Queue::notify`].
    pub fn submit(&mut self, buffers: &[Buffer]) -> Option<u16> {
        self.inner.submit(buffers)
    }

    /// Rings the doorbell: the device looks at the queue.
    pub fn notify(&mut self) {
        self.doorbell.write16(0, self.index);
    }

    /// A request the device finished: (its id, the bytes it wrote) -
    /// checked (the module's comment).
    pub fn take_used(&mut self) -> Option<(u16, u32)> {
        // The harness's ring lies told at every look too, not only after
        // an interrupt (the code review of ddk-1): a device that finished
        // before the driver waited was otherwise never lied about.
        crate::lies::tell(crate::device::lying());
        self.inner.take_used()
    }

    /// The device moved its used index more than a ring ahead: nothing
    /// more is taken. Reset the device ([`Pci::restart`]).
    pub fn broken(&self) -> bool {
        self.inner.broken()
    }

    /// How often the device gave back what it was not given.
    pub fn lies(&self) -> u32 {
        self.inner.lies()
    }

    /// How many descriptors.
    pub fn size(&self) -> u16 {
        self.inner.size()
    }

    /// The queue's memory and layout, for a driver that reads its rings
    /// itself - then the library's checks do not stand between it and
    /// the device (the harness's ring lies still reach it).
    pub fn rings(&self) -> (*mut u8, Layout) {
        (self.inner.base(), self.layout())
    }

    fn layout(&self) -> Layout {
        Layout::legacy(self.inner.size())
    }
}

impl Pci {
    /// Finds the device's virtio structures (its capabilities), claims
    /// the BAR they are in and its interrupt (MSI-X, else MSI), and sets
    /// it up: reset, the `features` wanted of those offered (VERSION_1
    /// and ACCESS_PLATFORM always), each queue of `queues` at its place
    /// in the DMA memory (zeroed first), DRIVER_OK.
    pub fn start(device: &mut Device, features: u64, queues: &[QueueAt]) -> Result<(Pci, Vec<Queue>, Option<Interrupt>), &'static str> {
        let read = |at: u8| device.config_read(u16::from(at), 1) as u8;
        let structures = modern::structures(read).map_err(|_| "not a modern virtio device (its capabilities)")?;
        let bar = structures.main_bar().ok_or("its virtio structures are not in one BAR")?;
        let (registers, interrupt) = device.claim(bar, &[crate::kinds::MSIX, crate::kinds::MSI]).map_err(|_| "its BAR or interrupt could not be had")?;
        let window = |region: modern::Region| registers.window(region.offset as usize, region.length as usize);
        let common = window(structures.common).ok_or("its common configuration is outside its BAR")?;
        let notify = window(structures.notify).ok_or("its notify area is outside its BAR")?;
        let config = structures.device.and_then(window);
        let dma = device.dma();
        for queue in queues {
            if queue.offset % 4096 != 0 || dma.pointer(queue.offset, queue.room).is_none() {
                return Err("a queue's place is not a page inside the DMA memory");
            }
        }
        let mut pci = Pci {
            common: modern::Pci(common),
            notify,
            multiplier: structures.notify_multiplier,
            config,
            features,
            wanted: queues.to_vec(),
            accepted: 0,
            msix: interrupt.as_ref().is_some_and(Interrupt::msix),
            dma_base: dma.pointer(0, 0).ok_or("no DMA memory")?,
            dma_physical: dma.device_address(0).ok_or("no DMA memory")?,
        };
        let queues = pci.restart(dma)?;
        Ok((pci, queues, interrupt))
    }

    /// Resets the device and sets it up again, as `start` did: after a
    /// timeout or a broken queue. The old queues must not be used again.
    pub fn restart(&mut self, dma: &Dma) -> Result<Vec<Queue>, &'static str> {
        let wanted: Vec<Wanted> = self
            .wanted
            .iter()
            .map(|queue| {
                // The device must never see an old ring.
                let _ = dma.write(queue.offset, &alloc::vec![0u8; queue.room]);
                Wanted {
                    index: queue.index,
                    physical: self.dma_physical + queue.offset as u64,
                    room: queue.room,
                    vector: self.msix.then_some(0),
                }
            })
            .collect();
        let mut given = alloc::vec![Given { layout: Layout::legacy(1), notify_off: 0 }; wanted.len()];
        self.accepted = modern::start(&mut self.common, self.features, &wanted, &mut given)?;
        let mut queues = Vec::new();
        for (queue, given) in self.wanted.iter().zip(&given) {
            let at = u64::from(given.notify_off) * u64::from(self.multiplier);
            let doorbell = self.notify.window(at as usize, 2).ok_or("a queue's doorbell is outside the notify area")?;
            // SAFETY: the queue's place, inside the DMA memory (checked in
            // `start`), page-aligned, the device's and this queue's alone.
            let base = unsafe { self.dma_base.add(queue.offset) };
            // SAFETY: as above.
            let inner = unsafe { virtio::Queue::modern(base, given.layout) };
            // SAFETY: the used ring is inside the queue's place for as long
            // as the driver runs (the DMA memory is never unmapped).
            unsafe { crate::lies::ring(base.add(given.layout.used), given.layout.size) };
            queues.push(Queue { inner, doorbell, index: queue.index });
        }
        Ok(queues)
    }

    /// The features the device and the driver agreed on.
    pub fn features(&self) -> u64 {
        self.accepted
    }

    /// The device's own configuration structure, if it has one.
    pub fn config(&self) -> Option<&Registers> {
        self.config.as_ref()
    }

    /// Its status says it needs a reset (DEVICE_NEEDS_RESET), or it reads
    /// all ones (gone).
    pub fn needs_reset(&mut self) -> bool {
        use modern::Transport;
        let status = self.common.status();
        status == u8::MAX || modern::needs_reset(status)
    }
}
