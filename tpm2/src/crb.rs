//! The TPM's CRB interface (tpm-crb-1): the "Command Response Buffer"
//! of the TCG's PC Client Platform TPM Profile (PTP 6.5), how the
//! firmware TPMs most PCs have are reached - Intel's PTT, AMD's fTPM -
//! and QEMU's `tpm-crb`. Where the FIFO interface (`tis`) pushes a
//! command through one register a burst at a time, CRB has a buffer in
//! memory: the command is written into it whole, the TPM is told to
//! start, and the response is read from a buffer the same way.
//!
//! The registers, in locality 0's page (PTP table 25):
//!
//! | offset | register        |                                            |
//! |--------|-----------------|--------------------------------------------|
//! | 0x00   | TPM_LOC_STATE   | locAssigned, activeLocality, tpmRegValidSts |
//! | 0x08   | TPM_LOC_CTRL    | requestAccess, relinquish                  |
//! | 0x0C   | TPM_LOC_STS     | Granted                                    |
//! | 0x30   | TPM_CRB_INTF_ID | interface type (1: CRB), vendor, device    |
//! | 0x40   | CTRL_REQ        | cmdReady, goIdle  - the control area: the  |
//! | 0x44   | CTRL_STS        | tpmSts (fatal), tpmIdle   TPM2 table's     |
//! | 0x48   | CTRL_CANCEL     |                           address names it |
//! | 0x4C   | CTRL_START      |                                            |
//! | 0x58   | CTRL_CMD_SIZE   | then the command buffer's size and address |
//! | 0x5C   | CTRL_CMD_LADDR  |                                            |
//! | 0x60   | CTRL_CMD_HADDR  |                                            |
//! | 0x64   | CTRL_RSP_SIZE   | and the response buffer's                  |
//! | 0x68   | CTRL_RSP_ADDR   | (64 bits)                                  |
//! | 0x80   | the data buffer | where the buffers are on PTT and QEMU      |
//!
//! A command goes in this way (PTP 6.5.3; the start method is 7, "CRB",
//! with no ACPI method to call):
//!
//! 1. Locality 0 asked for (`LOC_CTRL.requestAccess`), until
//!    `LOC_STATE` says it is assigned, it is 0, and the register is
//!    valid.
//! 2. `CTRL_REQ.cmdReady` written, until the TPM clears it and is not
//!    idle (`CTRL_STS.tpmIdle`); a fatal error (`CTRL_STS.tpmSts`) is an
//!    error.
//! 3. The command written into the command buffer; `CTRL_CANCEL`
//!    cleared, `CTRL_START` set, until the TPM clears it. A command that
//!    takes too long is cancelled (`CTRL_CANCEL` set until `CTRL_START`
//!    clears, then cleared).
//! 4. The response read from the response buffer: its size from its
//!    header, never more than the buffer holds.
//! 5. `CTRL_REQ.goIdle` written, until the TPM clears it, and the
//!    locality given back (`LOC_CTRL.relinquish`) - after an error too.
//!
//! The buffers' addresses and sizes are the TPM's own (the control area
//! holds them), not the firmware table's, and they are physical
//! addresses: `Crb::new` takes them once, refuses any buffer that does
//! not start inside the page the driver was given, past the registers,
//! and cuts any size at the page's end (`buffers`). A TPM that names
//! another place, or a size past the page, or answers with a response
//! longer than its buffer, cannot make the driver read or write outside
//! its page.
//!
//! Not here: start methods 2 and 8 (an ACPI `_DSM` to call before the
//! TPM starts a command: AMD's fTPM, some others), buffers outside
//! locality 0's page (AMD's fTPM keeps them in reserved memory),
//! interrupts (the waits poll), and localities other than 0.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::tis::{Registers, MESSAGE_MAX, SIZE, TIMEOUT_A, TIMEOUT_B, TIMEOUT_C, TIMEOUT_COMMAND};
use crate::Transport;

// Locality 0's registers (PTP table 25), as offsets in the page.
pub const LOC_STATE: usize = 0x00;
pub const LOC_CTRL: usize = 0x08;
pub const LOC_STS: usize = 0x0C;
pub const INTF_ID: usize = 0x30;
pub const INTF_ID_HIGH: usize = 0x34;
/// The control area: where the TPM2 table's address points on a PC.
pub const CONTROL: usize = 0x40;
pub const CTRL_REQ: usize = 0x40;
pub const CTRL_STS: usize = 0x44;
pub const CTRL_CANCEL: usize = 0x48;
pub const CTRL_START: usize = 0x4C;
pub const CTRL_CMD_SIZE: usize = 0x58;
pub const CTRL_CMD_LADDR: usize = 0x5C;
pub const CTRL_CMD_HADDR: usize = 0x60;
pub const CTRL_RSP_SIZE: usize = 0x64;
pub const CTRL_RSP_ADDR: usize = 0x68;
/// The first byte past the registers: no buffer may start before it.
pub const DATA_BUFFER: usize = 0x80;

// LOC_STATE's bits.
pub const LOC_STATE_ASSIGNED: u32 = 0x02;
pub const LOC_STATE_ACTIVE_SHIFT: u32 = 2;
pub const LOC_STATE_VALID: u32 = 0x80;
// LOC_CTRL's.
pub const LOC_CTRL_REQUEST: u32 = 0x01;
pub const LOC_CTRL_RELINQUISH: u32 = 0x02;
// LOC_STS's.
pub const LOC_STS_GRANTED: u32 = 0x01;
// CTRL_REQ's.
pub const REQ_CMD_READY: u32 = 0x01;
pub const REQ_GO_IDLE: u32 = 0x02;
// CTRL_STS's.
pub const STS_FATAL: u32 = 0x01;
pub const STS_IDLE: u32 = 0x02;
// CTRL_START's and CTRL_CANCEL's.
pub const START: u32 = 0x01;
pub const CANCEL: u32 = 0x01;

/// INTF_ID's interface type (bits 0-3), which tells the two interfaces
/// apart in the same page: 0 the FIFO (PTP), 0xF the FIFO of TIS 1.3
/// (its register reads as all ones), 1 CRB.
pub const TYPE_FIFO: u32 = 0x0;
pub const TYPE_CRB: u32 = 0x1;
pub const TYPE_TIS13: u32 = 0xF;

/// Which interface the TPM in the page has, from INTF_ID (offset 0x30
/// in both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interface {
    Fifo,
    Crb,
}

/// The interface INTF_ID names, or None for a type neither driver
/// knows (or no device: all ones reads as TIS 1.3's FIFO, whose own
/// check then finds no TPM).
pub fn interface(intf_id: u32) -> Option<Interface> {
    match intf_id & 0xF {
        TYPE_FIFO | TYPE_TIS13 => Some(Interface::Fifo),
        TYPE_CRB => Some(Interface::Crb),
        _ => None,
    }
}

/// The command and response buffers, as offsets in the page, checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffers {
    pub command: usize,
    pub command_size: usize,
    pub response: usize,
    pub response_size: usize,
}

/// The buffers the control area names (`cmd_*`, `rsp_*`: its registers
/// as read), as offsets in the page at physical `base`, `size` bytes -
/// or why they are refused: a buffer that starts before the data buffer
/// (over the registers) or outside the page, or has less than a header's
/// room in it. A size that runs past the page is cut at its end (some
/// firmware gives sizes past the region the buffer is in; other systems'
/// drivers trim them the same way), and a size larger than MESSAGE_MAX
/// is taken as MESSAGE_MAX: nothing past the page is ever used.
pub fn buffers(base: u64, size: usize, cmd_size: u32, cmd_address: u64, rsp_size: u32, rsp_address: u64) -> Result<Buffers, String> {
    let one = |what: &str, address: u64, length: u32| -> Result<(usize, usize), String> {
        let Some(offset) = address.checked_sub(base).filter(|&o| o < size as u64 && o >= DATA_BUFFER as u64) else {
            return Err(format!("its {what} buffer ({address:#x}, {length:#x} bytes) does not start inside its page past the registers ({:#x}-{:#x})", base + DATA_BUFFER as u64, base + size as u64 - 1));
        };
        let offset = offset as usize;
        let usable = (length as usize).min(size - offset).min(MESSAGE_MAX);
        if usable < 10 {
            return Err(format!("its {what} buffer is {usable} bytes"));
        }
        Ok((offset, usable))
    };
    let (command, command_size) = one("command", cmd_address, cmd_size)?;
    let (response, response_size) = one("response", rsp_address, rsp_size)?;
    Ok(Buffers { command, command_size, response, response_size })
}

/// A TPM behind its CRB interface.
pub struct Crb<R: Registers> {
    registers: R,
    buffers: Buffers,
}

impl<R: Registers> Crb<R> {
    /// The interface, checked: INTF_ID says CRB, the control area's
    /// buffers are inside the page at physical `base` (`buffers`), taken
    /// once - a TPM that changes them later is not listened to. The TPM
    /// is left idle; nothing is sent.
    pub fn new(registers: R, base: u64) -> Result<Crb<R>, String> {
        let mut crb = Crb { registers, buffers: Buffers { command: 0, command_size: 0, response: 0, response_size: 0 } };
        let id = crb.registers.read32(INTF_ID);
        if id == 0xFFFF_FFFF {
            return Err(String::from("no TPM: its registers read as all ones"));
        }
        if interface(id) != Some(Interface::Crb) {
            return Err(format!("not the CRB interface (INTF_ID {id:#x})"));
        }
        let r = &mut crb.registers;
        let cmd_size = r.read32(CTRL_CMD_SIZE);
        let cmd_address = (r.read32(CTRL_CMD_HADDR) as u64) << 32 | r.read32(CTRL_CMD_LADDR) as u64;
        let rsp_size = r.read32(CTRL_RSP_SIZE);
        let rsp_address = (r.read32(CTRL_RSP_ADDR + 4) as u64) << 32 | r.read32(CTRL_RSP_ADDR) as u64;
        crb.buffers = buffers(base, SIZE, cmd_size, cmd_address, rsp_size, rsp_address)?;
        Ok(crb)
    }

    /// The vendor and device, as INTF_ID's high half gives them.
    pub fn vendor_device(&mut self) -> (u16, u16) {
        let id = self.registers.read32(INTF_ID_HIGH);
        (id as u16, (id >> 16) as u16)
    }

    pub fn buffers(&self) -> Buffers {
        self.buffers
    }

    pub fn registers(&mut self) -> &mut R {
        &mut self.registers
    }

    /// Until `done` holds of what `read` gives, or `limit` ms pass.
    fn wait(&mut self, limit: u64, offset: usize, done: impl Fn(u32) -> bool) -> Option<u32> {
        let start = self.registers.now();
        loop {
            let value = self.registers.read32(offset);
            if done(value) {
                return Some(value);
            }
            if self.registers.now().saturating_sub(start) > limit {
                return None;
            }
            self.registers.pause();
        }
    }

    fn ours(state: u32) -> bool {
        state & (LOC_STATE_VALID | LOC_STATE_ASSIGNED) == LOC_STATE_VALID | LOC_STATE_ASSIGNED && (state >> LOC_STATE_ACTIVE_SHIFT) & 7 == 0
    }

    fn request_locality(&mut self) -> Result<(), String> {
        self.registers.write32(LOC_CTRL, LOC_CTRL_REQUEST);
        self.wait(TIMEOUT_A, LOC_STATE, Self::ours).ok_or_else(|| String::from("the TPM did not give locality 0"))?;
        if self.registers.read32(LOC_STS) & LOC_STS_GRANTED == 0 {
            return Err(String::from("the TPM did not grant locality 0"));
        }
        Ok(())
    }

    fn release_locality(&mut self) {
        self.registers.write32(LOC_CTRL, LOC_CTRL_RELINQUISH);
        // Best effort: a TPM that keeps it assigned costs nothing here,
        // and the next request asks again.
        let _ = self.wait(TIMEOUT_C, LOC_STATE, |s| s & LOC_STATE_ASSIGNED == 0);
    }

    /// cmdReady: the TPM out of idle, ready for a command.
    fn ready(&mut self) -> Result<(), String> {
        self.registers.write32(CTRL_REQ, REQ_CMD_READY);
        self.wait(TIMEOUT_C, CTRL_REQ, |r| r & REQ_CMD_READY == 0).ok_or_else(|| String::from("the TPM did not become ready for a command"))?;
        let status = self.registers.read32(CTRL_STS);
        if status & STS_FATAL != 0 {
            return Err(String::from("the TPM is in a fatal error (CTRL_STS.tpmSts)"));
        }
        if status & STS_IDLE != 0 {
            return Err(String::from("the TPM stayed idle after cmdReady"));
        }
        Ok(())
    }

    /// goIdle: the TPM may drop what it held and save power.
    fn idle(&mut self) {
        self.registers.write32(CTRL_REQ, REQ_GO_IDLE);
        let _ = self.wait(TIMEOUT_C, CTRL_REQ, |r| r & REQ_GO_IDLE == 0);
    }

    fn send_and_receive(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        let b = self.buffers;
        if command.len() < 10 || command.len() > MESSAGE_MAX {
            return Err(format!("a command of {} bytes", command.len()));
        }
        if command.len() > b.command_size {
            return Err(format!("a command of {} bytes, more than the TPM's buffer ({} bytes)", command.len(), b.command_size));
        }
        self.ready()?;
        for (i, &byte) in command.iter().enumerate() {
            self.registers.write8(b.command + i, byte);
        }
        // Start: a cancel left over from before cleared first.
        self.registers.write32(CTRL_CANCEL, 0);
        self.registers.write32(CTRL_START, START);
        if self.wait(TIMEOUT_COMMAND, CTRL_START, |s| s & START == 0).is_none() {
            self.registers.write32(CTRL_CANCEL, CANCEL);
            let stopped = self.wait(TIMEOUT_B, CTRL_START, |s| s & START == 0).is_some();
            self.registers.write32(CTRL_CANCEL, 0);
            return Err(String::from(if stopped { "the TPM gave no response in time: cancelled" } else { "the TPM gave no response in time, and did not stop when cancelled" }));
        }
        if self.registers.read32(CTRL_STS) & STS_FATAL != 0 {
            return Err(String::from("the TPM is in a fatal error after the command (CTRL_STS.tpmSts)"));
        }
        // The header first; then as many bytes as it says, if the
        // buffer holds them.
        let mut response: Vec<u8> = (0..10).map(|i| self.registers.read8(b.response + i)).collect();
        let size = u32::from_be_bytes([response[2], response[3], response[4], response[5]]) as usize;
        if size < 10 || size > b.response_size {
            return Err(format!("a response of {size} bytes (its buffer holds {})", b.response_size));
        }
        response.extend((10..size).map(|i| self.registers.read8(b.response + i)));
        Ok(response)
    }
}

impl<R: Registers> Transport for Crb<R> {
    /// One command and its response, locality 0 asked for and given
    /// back around it, the TPM sent idle after it - after an error too.
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        if let Err(why) = self.request_locality() {
            // Half given (assigned, not granted) is given back too.
            self.release_locality();
            return Err(why);
        }
        let result = self.send_and_receive(command);
        self.idle();
        self.release_locality();
        result
    }
}
