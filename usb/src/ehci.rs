//! EHCI, the USB 2.0 host controller (K76): its registers, its two
//! schedules of queue heads and transfer descriptors, and the ports it
//! shares with its companion controllers.
//!
//! An EHCI controller talks to high-speed (480 Mbit/s) devices only. A
//! full- or low-speed one on its root port is handed to a companion
//! controller - UHCI or OHCI, a function of the same PCI device - by
//! setting the port's owner bit (EHCI 1.0, 4.2): its keyboards and mice
//! on most PCs of 2002-2012. A controller with no companion (QEMU's
//! `usb-ehci` alone) drives only what answers at high speed; QEMU's own
//! keyboard, mouse and stick all do.
//!
//! What the controller walks, in the DMA memory (`layout`):
//!
//!   - the **async schedule**: a ring of queue heads (QH) for control
//!     and bulk endpoints, from a head that never runs (its H bit set,
//!     its overlay halted). A control transfer's QH is linked for that
//!     transfer and taken out after (with the "interrupt on async
//!     advance" doorbell, so the controller holds no copy of it); a bulk
//!     endpoint's stays linked while its device is there;
//!   - the **periodic schedule**: the frame list, 1024 entries one a
//!     millisecond, each pointing to the same chain of interrupt QHs -
//!     so each interrupt endpoint is asked every frame (S-mask
//!     microframe 0), more often than any bInterval asks.
//!
//! Each QH has its own transfer descriptors (qTD, `layout::qtd`): a
//! transfer is written into them and linked into the QH's overlay while
//! the QH is idle - its overlay neither active nor halted - which the
//! controller then takes (EHCI 1.0, 4.10.2). Bulk and interrupt QHs keep
//! their data toggle in the overlay (DTC 0); control QHs take it from
//! each qTD (DTC 1): SETUP DATA0, data and status DATA1.
//!
//! Tested on the host against a simulated controller that walks the
//! same memory and checks the rules (`tests/ehci.rs`).

use crate::host::{Host, Pipe, Reset, Target};
use crate::xhci::{code, Bus, Dma, Failure, Setup, Speed, BULK_WAIT, WAIT};

/// PCI class, subclass and interface of an EHCI controller.
pub const CLASS: u8 = 0x0C;
pub const SUBCLASS: u8 = 0x03;
pub const INTERFACE: u8 = 0x20;

/// Capability registers (offsets from BAR 0).
pub mod cap {
    /// CAPLENGTH (byte 0) and HCIVERSION (bytes 2-3).
    pub const LENGTH_VERSION: usize = 0x00;
    pub const HCSPARAMS: usize = 0x04;
    pub const HCCPARAMS: usize = 0x08;
    /// HCSPARAMS: ports, port power control, companion controllers.
    pub const PORTS_MASK: u32 = 0xF;
    pub const PPC: u32 = 1 << 4;
    pub const N_CC_SHIFT: u32 = 12;
    /// HCCPARAMS: 64-bit addresses (and 64-byte structures' high words).
    pub const ADDRESSES_64: u32 = 1 << 0;
}

/// Operational registers (offsets from CAPLENGTH).
pub mod op {
    pub const USBCMD: usize = 0x00;
    pub const USBSTS: usize = 0x04;
    pub const USBINTR: usize = 0x08;
    pub const FRINDEX: usize = 0x0C;
    pub const CTRLDSSEGMENT: usize = 0x10;
    pub const PERIODICLISTBASE: usize = 0x14;
    pub const ASYNCLISTADDR: usize = 0x18;
    pub const CONFIGFLAG: usize = 0x40;
    pub const fn portsc(port: u8) -> usize {
        0x44 + 4 * (port as usize - 1)
    }

    /// USBCMD.
    pub const RUN: u32 = 1 << 0;
    pub const HCRESET: u32 = 1 << 1;
    pub const PERIODIC: u32 = 1 << 4;
    pub const ASYNC: u32 = 1 << 5;
    pub const DOORBELL: u32 = 1 << 6;
    /// Interrupt threshold: one microframe.
    pub const ITC_1: u32 = 1 << 16;

    /// USBSTS: the bits written as 1 to clear, then the states.
    pub const USBINT: u32 = 1 << 0;
    pub const ERROR: u32 = 1 << 1;
    pub const PORT_CHANGE: u32 = 1 << 2;
    pub const HOST_ERROR: u32 = 1 << 4;
    pub const ADVANCED: u32 = 1 << 5;
    pub const SAID: u32 = 0x3F;
    pub const HALTED: u32 = 1 << 12;
    pub const ASYNC_ON: u32 = 1 << 15;
}

/// PORTSC.
pub mod port {
    pub const CONNECTED: u32 = 1 << 0;
    pub const CONNECT_CHANGE: u32 = 1 << 1;
    pub const ENABLED: u32 = 1 << 2;
    pub const ENABLE_CHANGE: u32 = 1 << 3;
    pub const OVER_CURRENT_CHANGE: u32 = 1 << 5;
    pub const RESET: u32 = 1 << 8;
    /// Line status, bits 11:10: 01 is the K state - a low-speed device.
    pub const LINE_SHIFT: u32 = 10;
    pub const LINE_K: u32 = 0b01;
    pub const POWER: u32 = 1 << 12;
    pub const OWNER: u32 = 1 << 13;
    /// Written as 1 to clear: never written back as read.
    pub const CHANGES: u32 = CONNECT_CHANGE | ENABLE_CHANGE | OVER_CURRENT_CHANGE;
}

/// Queue heads and qTDs, as words (EHCI 1.0, 3.5 and 3.6).
pub mod qh {
    /// A link's T bit: nothing after.
    pub const END: u32 = 1;
    /// A link's type: a QH.
    pub const TYPE_QH: u32 = 1 << 1;
    /// Word offsets in a QH: the horizontal link, the endpoint's
    /// characteristics and capabilities, the current qTD, then the
    /// overlay (a qTD's words).
    pub const LINK: usize = 0;
    pub const CHARACTERISTICS: usize = 4;
    pub const CAPABILITIES: usize = 8;
    pub const CURRENT: usize = 12;
    pub const OVERLAY: usize = 16;
    /// In a qTD (and in the overlay, from OVERLAY): the next qTD, the
    /// alternate next, the token, five buffer pointers.
    pub const NEXT: usize = 0;
    pub const ALTERNATE: usize = 4;
    pub const TOKEN: usize = 8;
    pub const BUFFER: usize = 12;

    /// Characteristics.
    pub const ENDPOINT_SHIFT: u32 = 8;
    pub const SPEED_SHIFT: u32 = 12;
    pub const SPEED_HIGH: u32 = 2;
    pub const TOGGLE_FROM_QTD: u32 = 1 << 14;
    pub const HEAD: u32 = 1 << 15;
    pub const PACKET_SHIFT: u32 = 16;
    /// Capabilities: one transaction a microframe.
    pub const MULT_1: u32 = 1 << 30;
    /// S-mask: microframe 0 of every frame.
    pub const SMASK_0: u32 = 1;

    /// Token.
    pub const ACTIVE: u32 = 1 << 7;
    pub const HALTED: u32 = 1 << 6;
    pub const BUFFER_ERROR: u32 = 1 << 5;
    pub const BABBLE: u32 = 1 << 4;
    pub const TRANSACTION: u32 = 1 << 3;
    pub const PID_SHIFT: u32 = 8;
    pub const PID_OUT: u32 = 0;
    pub const PID_IN: u32 = 1;
    pub const PID_SETUP: u32 = 2;
    /// Three tries before an error halts the queue.
    pub const ERRORS_3: u32 = 3 << 10;
    pub const IOC: u32 = 1 << 15;
    pub const BYTES_SHIFT: u32 = 16;
    pub const BYTES_MASK: u32 = 0x7FFF;
    pub const TOGGLE: u32 = 1 << 31;

    /// The most one qTD moves: five pages, less where the first begins.
    pub const fn most(physical: u64) -> usize {
        5 * 4096 - (physical as usize & 0xFFF)
    }

    pub const fn characteristics(address: u8, endpoint: u8, packet: u16, toggle_from_qtd: bool, head: bool) -> u32 {
        address as u32 & 0x7F
            | (endpoint as u32 & 0xF) << ENDPOINT_SHIFT
            | SPEED_HIGH << SPEED_SHIFT
            | if toggle_from_qtd { TOGGLE_FROM_QTD } else { 0 }
            | if head { HEAD } else { 0 }
            | (packet as u32 & 0x7FF) << PACKET_SHIFT
    }

    pub const fn token(pid: u32, length: usize, toggle: bool, ioc: bool) -> u32 {
        ACTIVE | pid << PID_SHIFT | ERRORS_3 | if ioc { IOC } else { 0 } | (length as u32 & BYTES_MASK) << BYTES_SHIFT | if toggle { TOGGLE } else { 0 }
    }

    pub const fn remaining(token: u32) -> usize {
        ((token >> BYTES_SHIFT) & BYTES_MASK) as usize
    }
}

/// The DMA memory: the frame list, the QHs (128 bytes each - a 64-bit
/// controller reads 68), each QH's four qTDs (64 bytes each: 52 read),
/// a page for what control transfers move, 64 bytes of IN buffer a QH.
pub mod layout {
    pub const PAGE: usize = 4096;
    pub const FRAME_LIST: usize = 0x0000;
    pub const FRAMES: usize = 1024;
    pub const QHS: usize = 0x1000;
    pub const QH_SIZE: usize = 128;
    pub const QH_COUNT: usize = 64;
    pub const QTDS: usize = QHS + QH_COUNT * QH_SIZE;
    pub const QTD_SIZE: usize = 64;
    pub const QTDS_A_QH: usize = 4;
    pub const CONTROL_DATA: usize = QTDS + QH_COUNT * QTDS_A_QH * QTD_SIZE;
    pub const IN_BUFFERS: usize = CONTROL_DATA + PAGE;
    pub const IN_BUFFER: usize = 64;
    pub const NEEDED: usize = IN_BUFFERS + QH_COUNT * IN_BUFFER;
    /// QH 0 is the async schedule's head, QH 1 the control transfers';
    /// pipes are the rest.
    pub const HEAD_QH: usize = 0;
    pub const CONTROL_QH: usize = 1;
    pub const FIRST_PIPE: usize = 2;
    pub const fn qh(n: usize) -> usize {
        QHS + n * QH_SIZE
    }
    pub const fn qtd(n: usize, k: usize) -> usize {
        QTDS + (n * QTDS_A_QH + k) * QTD_SIZE
    }
    pub const fn in_buffer(n: usize) -> usize {
        IN_BUFFERS + n * IN_BUFFER
    }
    /// The control transfer's SETUP bytes: in its QH's IN buffer.
    pub const SETUP: usize = in_buffer(CONTROL_QH);
    const _: () = assert!(NEEDED <= 101 * PAGE);
    const _: () = assert!(QHS % 32 == 0 && QTDS % 32 == 0 && CONTROL_DATA % PAGE == 0);
}

/// An opened endpoint.
#[derive(Clone, Copy, Debug)]
struct PipeState {
    target: Target,
    periodic: bool,
    /// An interrupt pipe's packet asked for: its length.
    queued: Option<usize>,
}

/// An EHCI controller, started.
pub struct Controller<B: Bus> {
    bus: B,
    dma: Dma,
    operational: usize,
    pub version: u16,
    pub ports: u8,
    /// Companion controllers (HCSPARAMS N_CC): 0 - full- and low-speed
    /// devices cannot be driven here.
    pub companions: u8,
    pipes: [Option<PipeState>; layout::QH_COUNT],
    /// The periodic chain's first QH's link (END: none).
    periodic_first: u32,
}

/// Why a halted qTD stopped, as xHCI's completion codes (what the class
/// drivers look at): a stall, babble, or a transaction error.
pub fn failure_of(token: u32) -> Failure {
    Failure::Code(if token & qh::BABBLE != 0 {
        code::BABBLE
    } else if token & (qh::TRANSACTION | qh::BUFFER_ERROR) != 0 {
        code::TRANSACTION
    } else {
        code::STALL
    })
}

impl<B: Bus> Controller<B> {
    /// Resets the controller, lays out its schedules, starts it and
    /// routes every port to it (CONFIGFLAG). `interrupts`: it raises one
    /// for finished transfers and port changes.
    pub fn start(mut bus: B, dma: Dma, interrupts: bool) -> Result<Controller<B>, &'static str> {
        let first = bus.read(cap::LENGTH_VERSION);
        let (length, version) = ((first & 0xFF) as usize, (first >> 16) as u16);
        let structural = bus.read(cap::HCSPARAMS);
        let parameters = bus.read(cap::HCCPARAMS);
        let ports = (structural & cap::PORTS_MASK) as u8;
        let companions = ((structural >> cap::N_CC_SHIFT) & 0xF) as u8;
        if length < 0x10 || ports == 0 || length + op::portsc(ports) + 4 > bus.size() {
            return Err("its registers are not an EHCI controller's");
        }
        if dma.size() < layout::NEEDED {
            return Err("too little DMA memory");
        }
        // Every structure is addressed by its low 32 bits, the high ones
        // CTRLDSSEGMENT's: all the memory in one 4 GiB segment.
        let segment = dma.physical(0) >> 32;
        if dma.physical(layout::NEEDED - 1) >> 32 != segment || (segment != 0 && parameters & cap::ADDRESSES_64 == 0) {
            return Err("its DMA memory is where it cannot reach");
        }
        let mut c = Controller { bus, dma, operational: length, version, ports, companions, pipes: [None; layout::QH_COUNT], periodic_first: qh::END };
        // Stopped, then reset (EHCI 1.0, 2.3.1: HCRESET only when halted).
        let command = c.read(op::USBCMD);
        c.write(op::USBCMD, command & !op::RUN);
        if !c.wait(|c| c.read(op::USBSTS) & op::HALTED != 0) {
            return Err("it would not stop");
        }
        c.write(op::USBCMD, op::HCRESET);
        if !c.wait(|c| c.read(op::USBCMD) & op::HCRESET == 0) {
            return Err("it would not reset");
        }
        c.dma.zero(0, layout::NEEDED);
        for n in 0..layout::FRAMES {
            c.dma.write32(layout::FRAME_LIST + 4 * n, qh::END);
        }
        // The async head: linked to itself, never run (halted overlay).
        let head = layout::qh(layout::HEAD_QH);
        let head_link = c.link_of(layout::HEAD_QH);
        c.dma.write32(head + qh::LINK, head_link);
        c.dma.write32(head + qh::CHARACTERISTICS, qh::characteristics(0, 0, 64, false, true));
        c.dma.write32(head + qh::CAPABILITIES, qh::MULT_1);
        c.dma.write32(head + qh::OVERLAY + qh::NEXT, qh::END);
        c.dma.write32(head + qh::OVERLAY + qh::ALTERNATE, qh::END);
        c.dma.write32(head + qh::OVERLAY + qh::TOKEN, qh::HALTED);
        if parameters & cap::ADDRESSES_64 != 0 {
            c.write(op::CTRLDSSEGMENT, segment as u32);
        }
        let (frames, async_head) = (c.dma.physical(layout::FRAME_LIST) as u32, c.dma.physical(head) as u32);
        c.write(op::PERIODICLISTBASE, frames);
        c.write(op::ASYNCLISTADDR, async_head);
        c.write(op::USBINTR, if interrupts { op::USBINT | op::ERROR | op::PORT_CHANGE | op::HOST_ERROR } else { 0 });
        c.write(op::USBCMD, op::RUN | op::PERIODIC | op::ASYNC | op::ITC_1);
        if !c.wait(|c| c.read(op::USBSTS) & op::HALTED == 0) {
            return Err("it would not run");
        }
        // Every port ours (EHCI 1.0, 4.1): until now the companions'.
        c.write(op::CONFIGFLAG, 1);
        if structural & cap::PPC != 0 {
            for port in 1..=ports {
                let status = c.portsc(port);
                c.write_portsc(port, status | port::POWER);
            }
        }
        // Power good, and a device's connect seen (20 ms).
        c.pause_for(2);
        Ok(c)
    }

    fn read(&mut self, register: usize) -> u32 {
        self.bus.read(self.operational + register)
    }

    fn write(&mut self, register: usize, value: u32) {
        self.bus.write(self.operational + register, value)
    }

    fn wait(&mut self, mut done: impl FnMut(&mut Self) -> bool) -> bool {
        self.wait_within(WAIT, &mut done)
    }

    fn wait_within(&mut self, ticks: u64, done: &mut impl FnMut(&mut Self) -> bool) -> bool {
        let deadline = self.bus.ticks() + ticks;
        loop {
            if done(self) {
                return true;
            }
            if self.bus.ticks() >= deadline {
                return false;
            }
            self.bus.pause();
        }
    }

    pub fn portsc(&mut self, port: u8) -> u32 {
        self.read(op::portsc(port))
    }

    /// PORTSC written without clearing a change it did not mean to.
    fn write_portsc(&mut self, port: u8, value: u32) {
        self.write(op::portsc(port), value & !port::CHANGES)
    }

    /// A QH's link: its address and type.
    fn link_of(&self, n: usize) -> u32 {
        self.dma.physical(layout::qh(n)) as u32 | qh::TYPE_QH
    }

    fn qtd_link(&self, n: usize, k: usize) -> u32 {
        self.dma.physical(layout::qtd(n, k)) as u32
    }

    /// A qTD written: `length` bytes at `physical`, linked to `next`.
    fn write_qtd(&mut self, at: usize, next: u32, token: u32, physical: u64) {
        for k in 0..5 {
            let page = if k == 0 { physical } else { (physical & !0xFFF) + 4096 * k as u64 };
            self.dma.write32(at + qh::BUFFER + 4 * k, page as u32);
        }
        self.dma.write32(at + qh::NEXT, next);
        self.dma.write32(at + qh::ALTERNATE, qh::END);
        self.dma.write32(at + qh::TOKEN, token);
    }

    /// A QH set up for an endpoint, its overlay empty: not linked yet.
    fn write_qh(&mut self, n: usize, target: Target, toggle_from_qtd: bool, periodic: bool) {
        let at = layout::qh(n);
        self.dma.zero(at, layout::QH_SIZE);
        self.dma.write32(at + qh::LINK, qh::END);
        self.dma.write32(at + qh::CHARACTERISTICS, qh::characteristics(target.address, target.number(), target.packet, toggle_from_qtd, false));
        self.dma.write32(at + qh::CAPABILITIES, qh::MULT_1 | if periodic { qh::SMASK_0 } else { 0 });
        self.dma.write32(at + qh::OVERLAY + qh::NEXT, qh::END);
        self.dma.write32(at + qh::OVERLAY + qh::ALTERNATE, qh::END);
    }

    /// A transfer handed to an idle QH: its first qTD linked from the
    /// overlay (EHCI 1.0, 4.10.2) - the alternate first, so a short
    /// packet before cannot send the controller elsewhere.
    fn arm(&mut self, n: usize, first: u32) {
        let overlay = layout::qh(n) + qh::OVERLAY;
        self.dma.write32(overlay + qh::ALTERNATE, qh::END);
        self.dma.write32(overlay + qh::NEXT, first);
    }

    fn link_async(&mut self, n: usize) {
        let head = layout::qh(layout::HEAD_QH);
        let after = self.dma.read32(head + qh::LINK);
        self.dma.write32(layout::qh(n) + qh::LINK, after);
        let link = self.link_of(n);
        self.dma.write32(head + qh::LINK, link);
    }

    /// Out of the async ring, and the controller told to drop any copy
    /// it holds (the doorbell; EHCI 1.0, 4.8.2) before the QH is used
    /// again.
    fn unlink_async(&mut self, n: usize) {
        let link = self.link_of(n);
        let mut at = layout::HEAD_QH;
        for _ in 0..layout::QH_COUNT {
            let next = self.dma.read32(layout::qh(at) + qh::LINK);
            if next == link {
                let after = self.dma.read32(layout::qh(n) + qh::LINK);
                self.dma.write32(layout::qh(at) + qh::LINK, after);
                break;
            }
            let Some(index) = self.index_of(next) else { return };
            if index == layout::HEAD_QH {
                return; // not in the ring
            }
            at = index;
        }
        if self.read(op::USBSTS) & op::ASYNC_ON != 0 {
            let command = self.read(op::USBCMD);
            self.write(op::USBCMD, command | op::DOORBELL);
            self.wait(|c| c.read(op::USBSTS) & op::ADVANCED != 0);
            self.write(op::USBSTS, op::ADVANCED);
        }
    }

    /// The QH a link names, if it is one of ours.
    fn index_of(&self, link: u32) -> Option<usize> {
        let base = self.dma.physical(layout::QHS) as u32;
        let address = link & !0x1F;
        let n = (address.checked_sub(base)? as usize) / layout::QH_SIZE;
        (n < layout::QH_COUNT && address == self.dma.physical(layout::qh(n)) as u32).then_some(n)
    }

    fn set_frames(&mut self, link: u32) {
        self.periodic_first = link;
        for n in 0..layout::FRAMES {
            self.dma.write32(layout::FRAME_LIST + 4 * n, link);
        }
    }

    fn link_periodic(&mut self, n: usize) {
        let first = self.periodic_first;
        self.dma.write32(layout::qh(n) + qh::LINK, first);
        let link = self.link_of(n);
        self.set_frames(link);
    }

    /// Out of the periodic chain; then a frame waited for, after which
    /// the controller is done with it.
    fn unlink_periodic(&mut self, n: usize) {
        let link = self.link_of(n);
        let after = self.dma.read32(layout::qh(n) + qh::LINK);
        if self.periodic_first == link {
            self.set_frames(after);
        } else {
            let mut at = self.periodic_first;
            while let Some(index) = (at & qh::END == 0).then(|| self.index_of(at)).flatten() {
                let next = self.dma.read32(layout::qh(index) + qh::LINK);
                if next == link {
                    self.dma.write32(layout::qh(index) + qh::LINK, after);
                    break;
                }
                at = next;
            }
        }
        self.pause_for(1);
    }

    fn pipe(&self, pipe: Pipe) -> Option<PipeState> {
        let n = usize::from(pipe.0);
        if n < layout::FIRST_PIPE {
            return None;
        }
        self.pipes.get(n).copied().flatten()
    }

    /// The token of qTD `k` of QH `n`.
    fn token(&self, n: usize, k: usize) -> u32 {
        self.dma.read32(layout::qtd(n, k) + qh::TOKEN)
    }

    /// The physical addresses a transfer may use: the DMA memory's 4 GiB
    /// segment (CTRLDSSEGMENT), the whole transfer.
    fn reachable(&self, start: u64, length: usize) -> bool {
        let segment = self.dma.physical(0) >> 32;
        start >> 32 == segment && (start + length.max(1) as u64 - 1) >> 32 == segment
    }
}

impl<B: Bus> Host for Controller<B> {
    fn ports(&self) -> u8 {
        self.ports
    }

    fn connected(&mut self, port: u8) -> bool {
        self.portsc(port) & port::CONNECTED != 0
    }

    fn changed(&mut self, port: u8) -> bool {
        let status = self.portsc(port);
        if status & port::CONNECT_CHANGE == 0 {
            return false;
        }
        self.write(op::portsc(port), (status & !port::CHANGES) | port::CONNECT_CHANGE);
        true
    }

    /// A low-speed device (the line in the K state) goes to the companion
    /// at once; any other is reset for 50 ms (USB 2.0, 7.1.7.5), and one
    /// that is not then enabled is full speed, the companion's too
    /// (EHCI 1.0, 4.2.2).
    fn reset_port(&mut self, port: u8) -> Result<Reset, &'static str> {
        let status = self.portsc(port);
        if status & port::CONNECTED == 0 {
            return Err("nothing on the port");
        }
        let release = |c: &mut Self, speed: Speed| {
            if c.companions == 0 {
                return Err("a full- or low-speed device on a USB 2.0 controller without a companion: not driven");
            }
            let status = c.portsc(port);
            c.write_portsc(port, status | port::OWNER);
            Ok(Reset::Companion(speed))
        };
        if (status >> port::LINE_SHIFT) & 0b11 == port::LINE_K {
            return release(self, Speed::Low);
        }
        self.write_portsc(port, (status | port::RESET) & !port::ENABLED);
        self.pause_for(5);
        let status = self.portsc(port);
        self.write_portsc(port, status & !port::RESET);
        if !self.wait(|c| c.portsc(port) & port::RESET == 0) {
            return Err("the port would not come out of its reset");
        }
        // Reset recovery (USB 2.0, 7.1.7.5: 10 ms).
        self.pause_for(1);
        let status = self.portsc(port);
        if status & port::CONNECTED == 0 {
            return Err("the device went in its reset");
        }
        if status & port::ENABLED == 0 {
            return release(self, Speed::Full);
        }
        Ok(Reset::Device(Speed::High))
    }

    fn control(&mut self, target: Target, setup: Setup, out: &[u8]) -> Result<usize, Failure> {
        if target.speed != Speed::High {
            return Err(Failure::Code(0));
        }
        let n = layout::CONTROL_QH;
        let length = usize::from(setup.length).min(layout::PAGE);
        if !setup.is_in() {
            self.dma.write_bytes(layout::CONTROL_DATA, &out[..length.min(out.len())]);
        }
        self.dma.write_bytes(layout::SETUP, &setup.to_u64().to_le_bytes());
        let (setup_at, data_at, status_at) = (layout::qtd(n, 0), layout::qtd(n, 1), layout::qtd(n, 2));
        let status_link = self.qtd_link(n, 2);
        let data_link = self.qtd_link(n, 1);
        let setup_physical = self.dma.physical(layout::SETUP);
        let data_physical = self.dma.physical(layout::CONTROL_DATA);
        // The status stage goes the other way from the data (IN if none).
        let (status_pid, data_pid) = if setup.is_in() { (qh::PID_OUT, qh::PID_IN) } else { (qh::PID_IN, qh::PID_OUT) };
        let status_pid = if length == 0 { qh::PID_IN } else { status_pid };
        self.write_qtd(status_at, qh::END, qh::token(status_pid, 0, true, true), 0);
        if length > 0 {
            self.write_qtd(data_at, status_link, qh::token(data_pid, length, true, false), data_physical);
        }
        self.write_qtd(setup_at, if length > 0 { data_link } else { status_link }, qh::token(qh::PID_SETUP, 8, false, false), setup_physical);
        self.write_qh(n, target, true, false);
        let first = self.qtd_link(n, 0);
        self.arm(n, first);
        self.link_async(n);
        let finished = self.wait(|c| {
            let any_halted = (0..3).any(|k| c.token(n, k) & qh::HALTED != 0);
            any_halted || c.token(n, 2) & qh::ACTIVE == 0
        });
        self.unlink_async(n);
        if !finished {
            return Err(Failure::TimedOut);
        }
        for k in 0..3 {
            let token = self.token(n, k);
            if token & qh::HALTED != 0 {
                return Err(failure_of(token));
            }
        }
        Ok(if length > 0 { length - qh::remaining(self.token(n, 1)).min(length) } else { 0 })
    }

    fn control_data(&self, length: usize) -> &[u8] {
        self.dma.bytes(layout::CONTROL_DATA, length.min(layout::PAGE))
    }

    fn open(&mut self, target: Target, interval: Option<u8>) -> Result<Pipe, &'static str> {
        if target.speed != Speed::High {
            return Err("not a high-speed device");
        }
        if target.number() == 0 || target.packet == 0 || (interval.is_some() && !target.is_in()) {
            return Err("not an endpoint opened here");
        }
        let n = (layout::FIRST_PIPE..layout::QH_COUNT).find(|&n| self.pipes[n].is_none()).ok_or("no queue head left")?;
        let periodic = interval.is_some();
        self.write_qh(n, target, false, periodic);
        if periodic {
            self.link_periodic(n);
        } else {
            self.link_async(n);
        }
        self.pipes[n] = Some(PipeState { target, periodic, queued: None });
        Ok(Pipe(n as u8))
    }

    fn close_device(&mut self, address: u8) {
        for n in layout::FIRST_PIPE..layout::QH_COUNT {
            let Some(state) = self.pipes[n] else { continue };
            if state.target.address != address {
                continue;
            }
            if state.periodic {
                self.unlink_periodic(n);
            } else {
                self.unlink_async(n);
            }
            self.pipes[n] = None;
        }
    }

    fn queue_in(&mut self, pipe: Pipe, length: usize) -> Result<(), &'static str> {
        let Some(mut state) = self.pipe(pipe).filter(|s| s.periodic) else { return Err("not an interrupt pipe") };
        let n = usize::from(pipe.0);
        let length = length.min(layout::IN_BUFFER).min(usize::from(state.target.packet));
        let overlay = layout::qh(n) + qh::OVERLAY;
        // A halted queue (a stall) starts again from DATA0.
        if self.dma.read32(overlay + qh::TOKEN) & qh::HALTED != 0 {
            self.dma.write32(overlay + qh::TOKEN, 0);
        }
        let buffer = self.dma.physical(layout::in_buffer(n));
        self.write_qtd(layout::qtd(n, 0), qh::END, qh::token(qh::PID_IN, length, false, true), buffer);
        let first = self.qtd_link(n, 0);
        self.arm(n, first);
        state.queued = Some(length);
        self.pipes[n] = Some(state);
        Ok(())
    }

    fn poll(&mut self, pipe: Pipe) -> Option<Result<usize, Failure>> {
        let mut state = self.pipe(pipe)?;
        let n = usize::from(pipe.0);
        let length = state.queued?;
        let token = self.token(n, 0);
        if token & qh::ACTIVE != 0 {
            return None;
        }
        state.queued = None;
        self.pipes[n] = Some(state);
        if token & qh::HALTED != 0 {
            return Some(Err(failure_of(token)));
        }
        Some(Ok(length - qh::remaining(token).min(length)))
    }

    fn in_data(&self, pipe: Pipe, length: usize) -> &[u8] {
        self.dma.bytes(layout::in_buffer(usize::from(pipe.0)), length.min(layout::IN_BUFFER))
    }

    /// One qTD at a time, each up to five pages: a short IN ends it.
    fn bulk(&mut self, pipe: Pipe, start: u64, length: usize) -> Result<usize, Failure> {
        let Some(state) = self.pipe(pipe).filter(|s| !s.periodic) else { return Err(Failure::Code(0)) };
        if !self.reachable(start, length) {
            return Err(Failure::Code(0));
        }
        let n = usize::from(pipe.0);
        let pid = if state.target.is_in() { qh::PID_IN } else { qh::PID_OUT };
        let overlay = layout::qh(n) + qh::OVERLAY;
        let mut moved = 0;
        loop {
            if self.dma.read32(overlay + qh::TOKEN) & qh::HALTED != 0 {
                return Err(Failure::Code(code::STALL));
            }
            let physical = start + moved as u64;
            let piece = (length - moved).min(qh::most(physical));
            self.write_qtd(layout::qtd(n, 0), qh::END, qh::token(pid, piece, false, true), physical);
            let first = self.qtd_link(n, 0);
            self.arm(n, first);
            if !self.wait_within(BULK_WAIT, &mut |c| c.token(n, 0) & qh::ACTIVE == 0) {
                // Still the controller's: the QH out of the ring, the
                // qTD taken back, the overlay emptied (its toggle kept),
                // and the QH back in.
                self.unlink_async(n);
                let token = self.token(n, 0);
                self.dma.write32(layout::qtd(n, 0) + qh::TOKEN, token & !qh::ACTIVE);
                let kept = self.dma.read32(overlay + qh::TOKEN) & qh::TOGGLE;
                self.dma.write32(overlay + qh::TOKEN, kept);
                self.dma.write32(overlay + qh::NEXT, qh::END);
                self.dma.write32(layout::qh(n) + qh::CURRENT, 0);
                self.link_async(n);
                return Err(Failure::TimedOut);
            }
            let token = self.token(n, 0);
            if token & qh::HALTED != 0 {
                return Err(failure_of(token));
            }
            let short = qh::remaining(token).min(piece);
            moved += piece - short;
            if short > 0 || moved >= length {
                return Ok(moved);
            }
        }
    }

    /// The overlay emptied: not halted, DATA0 next. The controller does
    /// not touch a halted or idle QH's overlay (EHCI 1.0, 4.10.2).
    fn reset_toggle(&mut self, pipe: Pipe) {
        let Some(state) = self.pipe(pipe) else { return };
        let n = usize::from(pipe.0);
        let overlay = layout::qh(n) + qh::OVERLAY;
        self.dma.write32(overlay + qh::TOKEN, 0);
        self.dma.write32(overlay + qh::NEXT, qh::END);
        self.dma.write32(overlay + qh::ALTERNATE, qh::END);
        let mut state = state;
        state.queued = None;
        self.pipes[n] = Some(state);
    }

    fn pause_for(&mut self, ticks: u64) {
        let deadline = self.bus.ticks() + ticks;
        while self.bus.ticks() < deadline {
            self.bus.pause();
        }
    }

    fn interrupt_seen(&mut self) -> bool {
        let said = self.read(op::USBSTS) & op::SAID;
        if said != 0 {
            self.write(op::USBSTS, said);
        }
        said != 0
    }
}
