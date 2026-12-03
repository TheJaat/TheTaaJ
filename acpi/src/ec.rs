//! The embedded controller (K17): the small computer on a laptop's board
//! that knows the battery, the lid, the fans and the hot keys. The
//! firmware's AML reads it as an address space (`EmbeddedControl`, 256
//! bytes) and the operating system carries each byte through two I/O
//! ports, as ACPI's chapter 12 says:
//!
//! - the command port reads as the status: OBF (bit 0, a byte is waiting
//!   in the data port), IBF (bit 1, the controller has not taken the
//!   last byte written yet), SCI_EVT (bit 5, it has an event to tell);
//! - a read is the command RD_EC (0x80), then the address, then the byte
//!   waited for; a write is WR_EC (0x81), the address, the byte;
//! - an event is the command QR_EC (0x84), which answers a number: the
//!   AML method `_Qxx` (in the controller's device) says what it means.
//!
//! Every wait is bounded (`WAIT_POLLS`, then `WAIT_PAUSES`): a
//! controller that stops answering makes an error, not a hang.

use crate::gpe::Io;

pub mod status {
    /// A byte is waiting in the data port.
    pub const OUTPUT_FULL: u8 = 1 << 0;
    /// The controller has not taken the last byte written.
    pub const INPUT_FULL: u8 = 1 << 1;
    /// The controller has an event to tell (QR_EC).
    pub const SCI_EVENT: u8 = 1 << 5;
}

pub mod command {
    pub const READ: u8 = 0x80;
    pub const WRITE: u8 = 0x81;
    pub const QUERY: u8 = 0x84;
}

/// The ports and what waiting between polls is: reaching the kernel for
/// each port access takes microseconds, so most answers come within the
/// quick polls; a slow controller is then given ticks.
pub trait Wait: Io {
    /// A pause of a tick (10 ms).
    fn pause(&mut self);
}

/// Polls before pausing: an answer usually takes tens of microseconds.
pub const WAIT_POLLS: u32 = 2000;
/// Pauses (ticks) before giving up: half a second.
pub const WAIT_PAUSES: u32 = 50;

/// An embedded controller: its two ports (from its `_CRS`: the data
/// port first, then the command and status port).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ec {
    pub data: u16,
    pub command: u16,
}

impl Ec {
    fn status(&self, io: &mut impl Wait) -> Result<u8, &'static str> {
        io.read8(self.command)
    }

    /// Waits until `ready` says yes of the status.
    fn wait(&self, io: &mut impl Wait, ready: impl Fn(u8) -> bool) -> Result<(), &'static str> {
        for round in 0..WAIT_POLLS + WAIT_PAUSES {
            if ready(self.status(io)?) {
                return Ok(());
            }
            if round >= WAIT_POLLS {
                io.pause();
            }
        }
        Err("the embedded controller did not answer")
    }

    fn input_empty(&self, io: &mut impl Wait) -> Result<(), &'static str> {
        self.wait(io, |s| s & status::INPUT_FULL == 0)
    }

    fn output_full(&self, io: &mut impl Wait) -> Result<(), &'static str> {
        self.wait(io, |s| s & status::OUTPUT_FULL != 0)
    }

    /// A command begun: a stale byte left in the data port (from a
    /// transaction cut short) taken out first, so that it is not read
    /// as this one's answer.
    fn begin(&self, io: &mut impl Wait, command: u8) -> Result<(), &'static str> {
        if self.status(io)? & status::OUTPUT_FULL != 0 {
            io.read8(self.data)?;
        }
        self.input_empty(io)?;
        io.write8(self.command, command)?;
        self.input_empty(io)
    }

    pub fn read(&self, io: &mut impl Wait, address: u8) -> Result<u8, &'static str> {
        self.begin(io, command::READ)?;
        io.write8(self.data, address)?;
        self.output_full(io)?;
        io.read8(self.data)
    }

    pub fn write(&self, io: &mut impl Wait, address: u8, value: u8) -> Result<(), &'static str> {
        self.begin(io, command::WRITE)?;
        io.write8(self.data, address)?;
        self.input_empty(io)?;
        io.write8(self.data, value)?;
        self.input_empty(io)
    }

    /// Whether the controller has an event to tell.
    pub fn has_event(&self, io: &mut impl Wait) -> Result<bool, &'static str> {
        Ok(self.status(io)? & status::SCI_EVENT != 0)
    }

    /// QR_EC: the event's number (`_Qxx`), or None if it had none after
    /// all (0).
    pub fn query(&self, io: &mut impl Wait) -> Result<Option<u8>, &'static str> {
        self.begin(io, command::QUERY)?;
        self.output_full(io)?;
        let n = io.read8(self.data)?;
        Ok((n != 0).then_some(n))
    }
}

/// The most events taken from the controller after one SCI: one that
/// always says it has another would otherwise keep `power` here.
pub const QUERIES_MAX: u32 = 32;
