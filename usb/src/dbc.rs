//! The xHCI Debug Capability (DbC, K226): a USB 3 port of the PC's own
//! xHCI controller turned into a USB *device* - a serial line to another
//! computer over an ordinary USB 3 (or USB-C) cable. On a laptop with no
//! serial port, this is where the kernel's messages and the debugger's
//! stub can go (as Linux's `xhci-dbc` and `earlyprintk=xdbc`).
//!
//! The controller does the device side by itself: when the other
//! computer enumerates it, it answers with the descriptors from the
//! context this sets up - a vendor-specific interface with one bulk OUT
//! and one bulk IN endpoint - and moves data on two transfer rings, as
//! for any endpoint, with events on an event ring of its own. Nothing of
//! the host controller's side is used: the DbC has its own registers (an
//! extended capability, ID 10) and its own memory, so it works beside
//! the `usb` driver, or without one.
//!
//! Vendor 0x1d6b, product 0x0010, protocol 0: the ids Linux's own DbC
//! uses, so that the computer at the other end - Linux - binds its
//! `usb_debug` serial driver to it and gives a `/dev/ttyUSB0`.
//!
//! Silent when it cannot work - no DbC, no cable, nobody enumerating:
//! `Dbc::start` gives None when there is no capability, `write` takes
//! nothing until the other side has configured the device, and nothing
//! here ever waits for the other side. A kernel's log must never stop
//! because a cable is not there.
//!
//! The registers (xHCI 1.2, 7.6.8), from the capability's start:
//!
//! ```text
//!   0x00 DCID       ID 10, next capability, event ring segments (max)
//!   0x04 DCDB       doorbell: 0 for OUT, 1 for IN (bits 15:8)
//!   0x08 DCERSTSZ   event ring segment table size
//!   0x10 DCERSTBA   its address
//!   0x18 DCERDP     the event ring's dequeue pointer
//!   0x20 DCCTRL     DCE (31: on), DRC (4: run changed), DCR (0: running)
//!   0x24 DCST       the root port it is on (31:24), events waiting (0)
//!   0x28 DCPORTSC   connected (0), enabled (1), changes (17, 21-23)
//!   0x30 DCCP       the context's address
//!   0x38 DCDDI1     vendor (31:16), protocol (7:0)
//!   0x3C DCDDI2     revision (31:16), product (15:0)
//! ```
//!
//! Not yet (written as "left" in its journal entry): the kernel's log
//! sent here (the log is `ci`'s, Era 22 - told to TheJat-WSL), the gdb
//! stub reading from it, and a real cable: QEMU's xHCI has no DbC, so
//! this is tested against a simulated one only.

use core::sync::atomic::{fence, Ordering};

use super::xhci::{cap, code, trb, Bus, Dma, Event, Ring};

/// The extended capability's ID.
pub const ID: u32 = 10;

/// Registers: offsets from the capability's start.
pub mod reg {
    pub const DCID: usize = 0x00;
    pub const DCDB: usize = 0x04;
    pub const DCERSTSZ: usize = 0x08;
    pub const DCERSTBA: usize = 0x10;
    pub const DCERDP: usize = 0x18;
    pub const DCCTRL: usize = 0x20;
    pub const DCST: usize = 0x24;
    pub const DCPORTSC: usize = 0x28;
    pub const DCCP: usize = 0x30;
    pub const DCDDI1: usize = 0x38;
    pub const DCDDI2: usize = 0x3C;

    /// DCCTRL: running (the other side configured it), link status
    /// events, halted OUT and IN, the run changed (write 1 to clear),
    /// the most burst (23:16), the address the other side gave
    /// (30:24), on.
    pub const RUNNING: u32 = 1 << 0;
    pub const LINK_EVENTS: u32 = 1 << 1;
    pub const HALTED_OUT: u32 = 1 << 2;
    pub const HALTED_IN: u32 = 1 << 3;
    pub const RUN_CHANGED: u32 = 1 << 4;
    pub const ENABLE: u32 = 1 << 31;

    /// DCPORTSC: connected, enabled, and the changes (write 1 to clear).
    pub const CONNECTED: u32 = 1 << 0;
    pub const PORT_ENABLED: u32 = 1 << 1;
    pub const PORT_CHANGES: u32 = 1 << 17 | 1 << 21 | 1 << 22 | 1 << 23;

    /// Doorbell targets.
    pub const DOORBELL_OUT: u32 = 0 << 8;
    pub const DOORBELL_IN: u32 = 1 << 8;
}

/// The endpoint IDs in the DbC's transfer events.
pub const ENDPOINT_OUT: u8 = 2;
pub const ENDPOINT_IN: u8 = 3;

/// Linux's DbC ids (see the module's documentation).
pub const VENDOR: u16 = 0x1d6b;
pub const PRODUCT: u16 = 0x0010;
pub const REVISION: u16 = 0x0010;

/// The DbC's own memory: three pages.
pub mod layout {
    /// The context: the info context (string addresses and lengths), the
    /// OUT endpoint's, the IN endpoint's - 64 bytes each.
    pub const CONTEXT: usize = 0x000;
    pub const CONTEXT_SIZE: usize = 64;
    /// The four string descriptors (64 bytes each): languages,
    /// manufacturer, product, serial number.
    pub const STRINGS: usize = 0x100;
    pub const STRING_SIZE: usize = 64;
    /// The event ring's one segment table entry.
    pub const ERST: usize = 0x200;
    /// The rings: 64 TRBs (1 KiB) each.
    pub const EVENT_RING: usize = 0x400;
    pub const OUT_RING: usize = 0x800;
    pub const IN_RING: usize = 0xC00;
    pub const RING_TRBS: usize = 64;
    /// What goes out, in CHUNKS pieces of CHUNK bytes: a page.
    pub const OUT_DATA: usize = 0x1000;
    /// What comes in, the same.
    pub const IN_DATA: usize = 0x2000;
    pub const CHUNK: usize = 512;
    pub const CHUNKS: usize = 8;
    /// All of it.
    pub const NEEDED: usize = 0x3000;
}

/// Where the DbC is: the offset of its capability from BAR 0, found by
/// walking the extended capabilities (HCCPARAMS1's xECP, in words; each
/// capability's next in bits 15:8, in words, 0 for the last).
pub fn find(bus: &mut impl Bus) -> Option<usize> {
    let mut at = ((bus.read(cap::HCCPARAMS1) >> 16) as usize) * 4;
    // A broken list could loop: no controller has more than a few dozen.
    for _ in 0..64 {
        if at == 0 || at + 0x40 > bus.size() {
            return None;
        }
        let header = bus.read(at);
        if header & 0xFF == ID {
            return Some(at);
        }
        let next = ((header >> 8) & 0xFF) as usize * 4;
        if next == 0 {
            return None;
        }
        at += next;
    }
    None
}

/// Where the DbC is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// On, waiting for a cable and the other side's enumeration.
    Waiting,
    /// The other side has configured it: data moves.
    Running,
}

/// The strings the other side reads (each at most 30 characters, ASCII).
pub struct Strings<'a> {
    pub manufacturer: &'a str,
    pub product: &'a str,
    pub serial: &'a str,
}

/// The Debug Capability, on and set up.
pub struct Dbc<B: Bus> {
    bus: B,
    dma: Dma,
    /// The capability's offset from BAR 0.
    base: usize,
    pub state: State,
    out: Ring,
    input: Ring,
    event_index: usize,
    event_cycle: bool,
    /// OUT chunks: the next to fill, and how many are in flight (they
    /// complete in order: one endpoint).
    out_next: usize,
    out_busy: usize,
    /// IN chunks: the next to complete, the bytes in it, how many of them
    /// were read; and how many chunks have data not yet read.
    in_next: usize,
    in_length: [usize; layout::CHUNKS],
    in_read: usize,
    in_full: usize,
    /// Bytes dropped: written while not running, or with every chunk in
    /// flight. Said by whoever writes, if it wants.
    pub dropped: u64,
}

impl<B: Bus> Dbc<B> {
    /// Sets the DbC up and switches it on, if the controller has one:
    /// None if not, or if the memory is too small. Never waits for the
    /// other side; `poll` notices it.
    pub fn start(mut bus: B, mut dma: Dma, strings: &Strings) -> Option<Dbc<B>> {
        let base = find(&mut bus)?;
        if dma.size() < layout::NEEDED {
            return None;
        }
        // Off first: a DbC left on by the firmware or by a kernel before
        // this one has other rings.
        bus.write(base + reg::DCCTRL, 0);
        dma.zero(0, layout::NEEDED);

        // The strings, as USB string descriptors (UTF-16), and the info
        // context: their addresses, then their lengths in one word.
        let languages = [4u8, 3, 0x09, 0x04]; // US English
        dma.write_bytes(layout::STRINGS, &languages);
        let mut lengths = u32::from(languages[0]);
        for (n, text) in [strings.manufacturer, strings.product, strings.serial].iter().enumerate() {
            let at = layout::STRINGS + (n + 1) * layout::STRING_SIZE;
            let length = string_descriptor(&mut dma, at, text);
            lengths |= (length as u32) << (8 * (n + 1));
        }
        for n in 0..4 {
            let address = dma.physical(layout::STRINGS + n * layout::STRING_SIZE);
            dma.write64(layout::CONTEXT + 8 * n, address);
        }
        dma.write32(layout::CONTEXT + 32, lengths);

        // The endpoints: bulk OUT and IN, 1024-byte packets (USB 3's),
        // the most burst the DbC says it takes, each its ring.
        let burst = (bus.read(base + reg::DCCTRL) >> 16) & 0xFF;
        let out = Ring::new(layout::OUT_RING, layout::RING_TRBS);
        let input = Ring::new(layout::IN_RING, layout::RING_TRBS);
        for (n, kind, ring) in [(1, super::xhci::ep::BULK_OUT, out), (2, super::xhci::ep::BULK_IN, input)] {
            let at = layout::CONTEXT + n * layout::CONTEXT_SIZE;
            // Error count 3, the type, the burst, the packet size.
            dma.write32(at + 4, 3 << 1 | kind << 3 | burst << 8 | 1024 << 16);
            let dequeue = ring.dequeue_for_controller(&dma);
            dma.write64(at + 8, dequeue);
            // The average TRB's length: a chunk.
            dma.write32(at + 16, layout::CHUNK as u32);
        }

        // The event ring: one segment.
        dma.write64(layout::ERST, dma.physical(layout::EVENT_RING));
        dma.write32(layout::ERST + 8, layout::RING_TRBS as u32);
        bus.write(base + reg::DCERSTSZ, 1);
        bus.write64(base + reg::DCERSTBA, dma.physical(layout::ERST));
        bus.write64(base + reg::DCERDP, dma.physical(layout::EVENT_RING));
        bus.write64(base + reg::DCCP, dma.physical(layout::CONTEXT));
        bus.write(base + reg::DCDDI1, u32::from(VENDOR) << 16);
        bus.write(base + reg::DCDDI2, u32::from(REVISION) << 16 | u32::from(PRODUCT));
        fence(Ordering::SeqCst);
        bus.write(base + reg::DCCTRL, reg::ENABLE | reg::LINK_EVENTS);
        // As Linux does: the port enabled, for a DbC that waits for it.
        let port = bus.read(base + reg::DCPORTSC) & !reg::PORT_CHANGES;
        bus.write(base + reg::DCPORTSC, port | reg::PORT_ENABLED);

        Some(Dbc {
            bus,
            dma,
            base,
            state: State::Waiting,
            out,
            input,
            event_index: 0,
            event_cycle: true,
            out_next: 0,
            out_busy: 0,
            in_next: 0,
            in_length: [0; layout::CHUNKS],
            in_read: 0,
            in_full: 0,
            dropped: 0,
        })
    }

    /// Looks at the DbC: whether the other side configured it or went
    /// away, and the events - chunks sent, chunks received. Cheap when
    /// nothing changed: two register reads and a look at the event ring.
    pub fn poll(&mut self) -> State {
        let control = self.bus.read(self.base + reg::DCCTRL);
        if control & reg::RUN_CHANGED != 0 {
            // Written back as read: clears RUN_CHANGED, keeps it on.
            self.bus.write(self.base + reg::DCCTRL, control);
            if control & reg::RUNNING != 0 {
                self.configured();
            } else {
                self.lost();
            }
        }
        let port = self.bus.read(self.base + reg::DCPORTSC);
        if port & reg::PORT_CHANGES != 0 {
            // Written back as read: clears the changes, keeps it enabled.
            self.bus.write(self.base + reg::DCPORTSC, port);
            if port & reg::CONNECTED == 0 {
                self.lost();
            }
        }
        while let Some(event) = self.take_event() {
            if let Event::Transfer { code: result, remaining, endpoint, .. } = event {
                let fine = matches!(result, code::SUCCESS | code::SHORT_PACKET);
                match endpoint {
                    ENDPOINT_OUT if self.out_busy > 0 => self.out_busy -= 1,
                    ENDPOINT_IN if self.state == State::Running && self.in_full < layout::CHUNKS => {
                        let chunk = (self.in_next + self.in_full) % layout::CHUNKS;
                        let got = if fine { layout::CHUNK.saturating_sub(remaining as usize) } else { 0 };
                        self.in_length[chunk] = got;
                        self.in_full += 1;
                    }
                    _ => {}
                }
            }
        }
        self.state
    }

    /// The other side configured the device: the IN chunks are queued
    /// for it to fill.
    fn configured(&mut self) {
        if self.state == State::Running {
            return;
        }
        self.state = State::Running;
        self.in_full = 0;
        self.in_read = 0;
        for _ in 0..layout::CHUNKS {
            self.queue_in(self.in_next);
            self.in_next = (self.in_next + 1) % layout::CHUNKS;
        }
        self.ring(reg::DOORBELL_IN);
    }

    /// The cable went, or the other side unconfigured it: what was in
    /// flight is lost, as on a serial line with nobody listening.
    fn lost(&mut self) {
        self.state = State::Waiting;
        self.out_busy = 0;
        self.in_full = 0;
        self.in_read = 0;
    }

    fn queue_in(&mut self, chunk: usize) {
        let address = self.dma.physical(layout::IN_DATA + chunk * layout::CHUNK);
        let mut ring = self.input;
        ring.push(&mut self.dma, address, layout::CHUNK as u32, trb::NORMAL << 10 | trb::SHORT_EVENT | trb::DONE_EVENT);
        self.input = ring;
    }

    fn ring(&mut self, target: u32) {
        fence(Ordering::SeqCst);
        self.bus.write(self.base + reg::DCDB, target);
    }

    fn take_event(&mut self) -> Option<Event> {
        let at = layout::EVENT_RING + 16 * self.event_index;
        let control = self.dma.read32(at + 12);
        if (control & trb::CYCLE != 0) != self.event_cycle {
            return None;
        }
        fence(Ordering::Acquire);
        let event = Event::from_trb(self.dma.read64(at), self.dma.read32(at + 8), control);
        self.event_index += 1;
        if self.event_index == layout::RING_TRBS {
            self.event_index = 0;
            self.event_cycle = !self.event_cycle;
        }
        let dequeue = self.dma.physical(layout::EVENT_RING + 16 * self.event_index);
        self.bus.write64(self.base + reg::DCERDP, dequeue);
        Some(event)
    }

    /// Sends what it can of `bytes`, at once: how many bytes it took.
    /// Nothing while not running; less than all when every chunk is in
    /// flight. Never waits.
    pub fn write(&mut self, bytes: &[u8]) -> usize {
        if self.poll() != State::Running {
            return 0;
        }
        let mut taken = 0;
        while taken < bytes.len() && self.out_busy < layout::CHUNKS {
            let length = (bytes.len() - taken).min(layout::CHUNK);
            let at = layout::OUT_DATA + self.out_next * layout::CHUNK;
            self.dma.write_bytes(at, &bytes[taken..taken + length]);
            let address = self.dma.physical(at);
            let mut ring = self.out;
            ring.push(&mut self.dma, address, length as u32, trb::NORMAL << 10 | trb::DONE_EVENT);
            self.out = ring;
            self.out_next = (self.out_next + 1) % layout::CHUNKS;
            self.out_busy += 1;
            taken += length;
        }
        if taken > 0 {
            self.ring(reg::DOORBELL_OUT);
        }
        taken
    }

    /// `write`, the rest counted as dropped: for a log, which goes on.
    pub fn write_or_drop(&mut self, bytes: &[u8]) {
        let taken = self.write(bytes);
        self.dropped += (bytes.len() - taken) as u64;
    }

    /// What the other side sent, into `into`: how many bytes. A chunk
    /// read to its end is queued again for the other side to fill.
    pub fn read(&mut self, into: &mut [u8]) -> usize {
        self.poll();
        let mut given = 0;
        while given < into.len() && self.in_full > 0 {
            let chunk = self.in_next;
            let length = self.in_length[chunk];
            let n = (length - self.in_read).min(into.len() - given);
            let at = layout::IN_DATA + chunk * layout::CHUNK + self.in_read;
            into[given..given + n].copy_from_slice(self.dma.bytes(at, n));
            given += n;
            self.in_read += n;
            if self.in_read == length {
                self.in_read = 0;
                self.in_full -= 1;
                self.queue_in(chunk);
                self.in_next = (self.in_next + 1) % layout::CHUNKS;
                self.ring(reg::DOORBELL_IN);
            }
        }
        given
    }

    /// Switches the DbC off: the other side sees the device go.
    pub fn stop(mut self) -> (B, Dma) {
        self.bus.write(self.base + reg::DCCTRL, 0);
        (self.bus, self.dma)
    }

    /// The registers, for tests and the caller's log.
    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }
}

/// A USB string descriptor of `text` (ASCII, at most 30 characters) at
/// `at`: its length byte, type 3, UTF-16LE. Returns its length.
fn string_descriptor(dma: &mut Dma, at: usize, text: &str) -> usize {
    let mut bytes = [0u8; layout::STRING_SIZE];
    let count = text.len().min((layout::STRING_SIZE - 2) / 2);
    let length = 2 + 2 * count;
    bytes[0] = length as u8;
    bytes[1] = 3;
    for (n, c) in text.bytes().take(count).enumerate() {
        bytes[2 + 2 * n] = if c.is_ascii() { c } else { b'?' };
    }
    dma.write_bytes(at, &bytes[..length]);
    length
}
