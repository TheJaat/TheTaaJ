//! General-purpose events (K17, K159): how the chipset tells the
//! operating system that something happened that the firmware's AML
//! knows about - a lid shut, a battery charged, the embedded
//! controller wanting attention, a card plugged in.
//!
//! The FADT names up to two GPE blocks of I/O ports. Each is a status
//! half then an enable half, a bit per event: event `base + 8 * byte +
//! bit`. An event whose status and enable bits are both set raises the
//! SCI (the same interrupt as the power button). The operating system
//! then runs the AML method `\_GPE._Lxx` (a level event: run, then the
//! status cleared) or `\_GPE._Exx` (an edge event: cleared, then run),
//! `xx` the event's number in hexadecimal.
//!
//! What may go wrong is guarded here, because a GPE left set holds the
//! SCI up and the interrupt comes back the moment it is taken:
//!
//! - at start every event is disabled and its status cleared - firmware
//!   may leave some on - and only those with a method are enabled;
//! - an event that is pending and has no method is disabled;
//! - an event that comes back more than `STORM` times in `STORM_TICKS`
//!   (its method does not quieten its source) is disabled, and said.
//!
//! Written against `Io`, so it runs on the host against simulated
//! ports, as the rest of the crate does.

use alloc::vec::Vec;

/// One GPE block: its ports and its first event number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub port: u16,
    /// The whole block's length in bytes: status half, enable half.
    pub length: u8,
    /// The number of its first event (0 for GPE0, GPE1_BASE for GPE1).
    pub base: u16,
}

impl Block {
    /// Bytes in each half.
    fn half(&self) -> u16 {
        u16::from(self.length / 2)
    }

    /// How many events it has.
    pub fn events(&self) -> u16 {
        self.half() * 8
    }

    fn holds(&self, gpe: u16) -> bool {
        gpe >= self.base && gpe - self.base < self.events()
    }
}

/// The biggest GPE block: 255 bytes is all the FADT's length byte says;
/// real ones are 4 to 32.
const LENGTH_MAX: u8 = 255;

/// The FADT's GPE blocks, from its bytes (with the 36-byte header):
/// GPE0_BLK at 80 and GPE1_BLK at 84 (32-bit port numbers), their
/// lengths at 92 and 93, GPE1_BASE at 94; or, in a FADT long enough,
/// X_GPE0_BLK at 220 and X_GPE1_BLK at 232 (generic addresses), which
/// win when they name I/O ports. A block in memory, of an odd length,
/// past the 64 KiB of ports, or overlapping the other, is left out.
pub fn blocks(fadt: &[u8]) -> Vec<Block> {
    let u8_at = |at: usize| fadt.get(at).copied();
    let u32_at = |at: usize| fadt.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")));
    // A generic address: space id, bit width, bit offset, access size,
    // then the address (8 bytes). Only space 1 (I/O) is used here.
    let x_port = |at: usize| -> Option<u64> {
        let gas = fadt.get(at..at + 12)?;
        let address = u64::from_le_bytes(gas[4..12].try_into().expect("eight bytes"));
        (gas[0] == 1 && address != 0).then_some(address)
    };
    let mut found: Vec<Block> = Vec::new();
    for (legacy, length_at, x_at, base) in [(80, 92, 220, Some(0u16)), (84, 93, 232, None)] {
        let Some(length) = u8_at(length_at) else { continue };
        let base = match base {
            Some(base) => base,
            None => u16::from(u8_at(94).unwrap_or(0)),
        };
        let port = x_port(x_at).or_else(|| u32_at(legacy).map(u64::from)).unwrap_or(0);
        if port == 0 || length == 0 || length % 2 != 0 || length > LENGTH_MAX {
            continue;
        }
        if port + u64::from(length) > 0x1_0000 {
            continue;
        }
        let block = Block { port: port as u16, length, base };
        let ports = |b: &Block| u32::from(b.port)..u32::from(b.port) + u32::from(b.length);
        let numbers = |b: &Block| b.base..b.base.saturating_add(b.events());
        let clash = found.iter().any(|other| {
            let (a, b) = (ports(other), ports(&block));
            let (m, n) = (numbers(other), numbers(&block));
            (a.start < b.end && b.start < a.end) || (m.start < n.end && n.start < m.end)
        });
        if !clash {
            found.push(block);
        }
    }
    found
}

/// The GPE ports, as `power` reaches them (through the kernel), or
/// simulated ones in the tests. A failed access is an error: the event
/// it was for is then left alone.
pub trait Io {
    fn read8(&mut self, port: u16) -> Result<u8, &'static str>;
    fn write8(&mut self, port: u16, value: u8) -> Result<(), &'static str>;
}

/// How an event's method is run: `_Lxx` (level) or `_Exx` (edge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Level,
    Edge,
}

/// An event that comes back this often...
pub const STORM: u32 = 200;
/// ...within this many ticks (2 s) is a storm: it is disabled.
pub const STORM_TICKS: u64 = 200;

/// The GPEs: the blocks, and what is known of each enabled event.
pub struct Gpes {
    pub blocks: Vec<Block>,
    /// The enabled events: number, trigger, and the storm count since
    /// `since`.
    enabled: Vec<Enabled>,
}

struct Enabled {
    gpe: u16,
    trigger: Trigger,
    count: u32,
    since: u64,
}

/// What `pending` found to do for one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Run its method (cleared already if it is an edge event; clear
    /// it with `done` after, if it is a level one).
    Run(u16, Trigger),
    /// It was pending with no method, or it came back too often: it is
    /// now disabled. Said once.
    Disabled(u16, &'static str),
}

impl Gpes {
    /// Disables and clears every event, then enables those `methods`
    /// names (number and trigger) that are in a block. Answers the
    /// GPEs, and how many of `methods` had no block.
    pub fn start(io: &mut impl Io, blocks: Vec<Block>, methods: &[(u16, Trigger)]) -> (Gpes, usize) {
        for block in &blocks {
            for i in 0..block.half() {
                let _ = io.write8(block.port + block.half() + i, 0);
                let _ = io.write8(block.port + i, 0xFF);
            }
        }
        let mut gpes = Gpes { blocks, enabled: Vec::new() };
        let mut outside = 0;
        for &(gpe, trigger) in methods {
            if gpes.enabled.iter().any(|e| e.gpe == gpe) {
                continue; // _Lxx and _Exx both: the first wins
            }
            if gpes.set_enable(io, gpe, true).is_ok() {
                gpes.enabled.push(Enabled { gpe, trigger, count: 0, since: 0 });
            } else {
                outside += 1;
            }
        }
        (gpes, outside)
    }

    /// How many events are enabled.
    pub fn enabled(&self) -> usize {
        self.enabled.len()
    }

    /// The port and bit of event `gpe` in its block's status half.
    fn place(&self, gpe: u16) -> Option<(&Block, u16, u8)> {
        let block = self.blocks.iter().find(|b| b.holds(gpe))?;
        let n = gpe - block.base;
        Some((block, n / 8, 1 << (n % 8)))
    }

    fn set_enable(&mut self, io: &mut impl Io, gpe: u16, on: bool) -> Result<(), &'static str> {
        let (block, byte, bit) = self.place(gpe).ok_or("no GPE block holds it")?;
        let port = block.port + block.half() + byte;
        let old = io.read8(port)?;
        io.write8(port, if on { old | bit } else { old & !bit })
    }

    /// Clears event `gpe`'s status (a 1 written to its bit only: the
    /// other bits' events are not ours to take).
    pub fn clear(&mut self, io: &mut impl Io, gpe: u16) -> Result<(), &'static str> {
        let (block, byte, bit) = self.place(gpe).ok_or("no GPE block holds it")?;
        io.write8(block.port + byte, bit)
    }

    /// After an SCI: the events that are pending (status and enable
    /// both set), and what to do for each. Edge events are cleared
    /// here, before their method runs, so that one that comes again
    /// while it runs is not lost. `now` is the time in ticks.
    pub fn pending(&mut self, io: &mut impl Io, now: u64) -> Vec<Work> {
        let mut work = Vec::new();
        for b in 0..self.blocks.len() {
            let block = self.blocks[b];
            for byte in 0..block.half() {
                let Ok(status) = io.read8(block.port + byte) else { continue };
                let Ok(enable) = io.read8(block.port + block.half() + byte) else { continue };
                let set = status & enable;
                for bit in (0..8).filter(|bit| set & (1 << bit) != 0) {
                    let gpe = block.base + byte * 8 + bit;
                    work.push(self.one(io, gpe, now));
                }
            }
        }
        work
    }

    fn one(&mut self, io: &mut impl Io, gpe: u16, now: u64) -> Work {
        let Some(at) = self.enabled.iter().position(|e| e.gpe == gpe) else {
            // Enabled by someone else (the firmware, behind our back):
            // nothing would ever clear it.
            let _ = self.set_enable(io, gpe, false);
            let _ = self.clear(io, gpe);
            return Work::Disabled(gpe, "pending, with no method to run");
        };
        let e = &mut self.enabled[at];
        if now.saturating_sub(e.since) > STORM_TICKS {
            e.since = now;
            e.count = 0;
        }
        e.count += 1;
        if e.count > STORM {
            self.enabled.remove(at);
            let _ = self.set_enable(io, gpe, false);
            let _ = self.clear(io, gpe);
            return Work::Disabled(gpe, "it came back too often: its method does not quieten it");
        }
        let trigger = e.trigger;
        if trigger == Trigger::Edge {
            let _ = self.clear(io, gpe);
        }
        Work::Run(gpe, trigger)
    }

    /// After a level event's method has run: its status cleared, so
    /// that it may come again.
    pub fn done(&mut self, io: &mut impl Io, gpe: u16, trigger: Trigger) {
        if trigger == Trigger::Level {
            let _ = self.clear(io, gpe);
        }
    }
}

/// An event's method name, `_Lxx` or `_Exx` (`xx` two hexadecimal
/// digits, upper case as ASL writes them, lower case accepted): its
/// number and trigger. Firmware with more than 256 events names them in
/// a GPE block device; those are not handled.
pub fn method(name: [u8; 4]) -> Option<(u16, Trigger)> {
    let trigger = match &name[..2] {
        b"_L" => Trigger::Level,
        b"_E" => Trigger::Edge,
        _ => return None,
    };
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u16);
    Some((digit(name[2])? << 4 | digit(name[3])?, trigger))
}
