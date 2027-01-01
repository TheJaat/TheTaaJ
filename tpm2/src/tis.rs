//! The TPM's FIFO interface, TIS (tpmd-1): how a command reaches a TPM
//! that sits at a fixed place in memory, as the TCG's "PC Client
//! Platform TPM Profile" (PTP) specification describes it - on a PC at
//! 0xFED40000, 0x5000 bytes, one page of registers for each of five
//! localities. QEMU's `tpm-tis` device is one; most discrete TPMs on
//! LPC or SPI are another.
//!
//! Only locality 0 is used, the one software that is not firmware uses.
//! A command goes in this way (PTP 5.5.2):
//!
//! 1. Locality 0 asked for (`ACCESS.requestUse`), until it is ours
//!    (`ACCESS.activeLocality`, with `tpmRegValidSts`).
//! 2. `STS.commandReady` written, until the TPM says it is ready.
//! 3. The command written to the FIFO, at most `STS.burstCount` bytes at
//!    a time; the TPM says it expects more (`STS.Expect`) until the last
//!    byte, and not after it - if it does, it did not take the command
//!    as sent.
//! 4. `STS.tpmGo` written, until `STS.dataAvail`: the response is ready.
//! 5. The response read, its size from its header, again by bursts; no
//!    data left after it.
//! 6. `STS.commandReady` written again (the TPM may drop what it held),
//!    and the locality given back.
//!
//! The registers are reached through `Registers`, which `tpmd` gives
//! over its mapping of the page and the tests over a model of the
//! device. Every wait has a limit (PTP's TIMEOUT_A to D, and a long one
//! for the command itself), so a TPM that stops answering is an error,
//! never a program that hangs.
//!
//! Not here: interrupts (the waits poll), the CRB interface (`crb`,
//! tpm-crb-1: the same `Registers`, the same `Transport`), and
//! localities other than 0.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::Transport;

/// The registers of locality 0 (PTP table 19), as offsets in the page.
pub const ACCESS: usize = 0x00;
pub const STS: usize = 0x18;
pub const DATA_FIFO: usize = 0x24;
pub const INTERFACE_ID: usize = 0x30;
pub const DID_VID: usize = 0xF00;

/// What a driver maps: locality 0's page. The interface has five, of
/// 0x1000 bytes each; localities 1 to 3 are for dynamic launch and
/// trusted code, and this driver uses locality 0 alone - the kernel hands
/// out nothing more (MaK-WSL's 305). Every register above is in it.
pub const SIZE: usize = 0x1000;
/// Where a PC has it.
pub const PC_ADDRESS: u64 = 0xFED4_0000;

// ACCESS's bits.
pub const ACCESS_VALID: u8 = 0x80;
pub const ACCESS_ACTIVE: u8 = 0x20;
pub const ACCESS_REQUEST_USE: u8 = 0x02;

// STS's bits.
pub const STS_VALID: u32 = 0x80;
pub const STS_COMMAND_READY: u32 = 0x40;
pub const STS_GO: u32 = 0x20;
pub const STS_DATA_AVAIL: u32 = 0x10;
pub const STS_EXPECT: u32 = 0x08;
/// TPM family, bits 26-27: 01 is TPM 2.0.
pub const STS_FAMILY_SHIFT: u32 = 26;

/// The waits, in milliseconds (PTP 5.5.1.4's TIMEOUT_A to C, and the
/// longest command: a primary key on a slow discrete TPM takes seconds).
pub const TIMEOUT_A: u64 = 750;
pub const TIMEOUT_B: u64 = 2_000;
pub const TIMEOUT_C: u64 = 200;
pub const TIMEOUT_COMMAND: u64 = 120_000;

/// The largest command or response taken: more than any TPM 2.0 has
/// (TPM2_PT_MAX_COMMAND_SIZE is 4 KiB on most).
pub const MESSAGE_MAX: usize = 8 * 1024;

/// The registers, and the time: what `Tis` needs of whoever drives it.
pub trait Registers {
    fn read8(&mut self, offset: usize) -> u8;
    fn write8(&mut self, offset: usize, value: u8);
    fn read32(&mut self, offset: usize) -> u32;
    fn write32(&mut self, offset: usize, value: u32);
    /// Milliseconds from any start, never going back.
    fn now(&mut self) -> u64;
    /// Between two looks at a register: a yield, a short sleep.
    fn pause(&mut self);
}

/// A TPM behind its FIFO interface.
pub struct Tis<R: Registers> {
    registers: R,
}

impl<R: Registers> Tis<R> {
    /// The interface, checked: a TPM 2.0 (STS's family), its registers
    /// valid. Nothing is sent.
    pub fn new(mut registers: R) -> Result<Tis<R>, String> {
        let access = registers.read8(ACCESS);
        if access == 0xFF {
            return Err(String::from("no TPM: its registers read as all ones"));
        }
        let mut tis = Tis { registers };
        tis.request_locality()?;
        let family = (tis.registers.read32(STS) >> STS_FAMILY_SHIFT) & 3;
        tis.release_locality();
        if family != 1 {
            return Err(format!("not a TPM 2.0 (STS's family is {family})"));
        }
        Ok(tis)
    }

    /// The vendor and device, as DID_VID gives them (vendor low).
    pub fn vendor_device(&mut self) -> (u16, u16) {
        let id = self.registers.read32(DID_VID);
        (id as u16, (id >> 16) as u16)
    }

    pub fn registers(&mut self) -> &mut R {
        &mut self.registers
    }

    /// Until `done` holds of what `read` gives, or `limit` ms pass.
    fn wait<T: Copy>(&mut self, limit: u64, read: impl Fn(&mut R) -> T, done: impl Fn(T) -> bool) -> Option<T> {
        let start = self.registers.now();
        loop {
            let value = read(&mut self.registers);
            if done(value) {
                return Some(value);
            }
            if self.registers.now().saturating_sub(start) > limit {
                return None;
            }
            self.registers.pause();
        }
    }

    fn request_locality(&mut self) -> Result<(), String> {
        let ours = |a: u8| a & (ACCESS_VALID | ACCESS_ACTIVE) == ACCESS_VALID | ACCESS_ACTIVE;
        if ours(self.registers.read8(ACCESS)) {
            return Ok(());
        }
        self.registers.write8(ACCESS, ACCESS_REQUEST_USE);
        self.wait(TIMEOUT_A, |r| r.read8(ACCESS), ours).map(|_| ()).ok_or_else(|| String::from("the TPM did not give locality 0"))
    }

    fn release_locality(&mut self) {
        // Writing activeLocality gives it up.
        self.registers.write8(ACCESS, ACCESS_ACTIVE);
    }

    /// STS's burst count: how many bytes the FIFO takes or gives now.
    fn burst(&mut self) -> Result<usize, String> {
        let burst = self.wait(TIMEOUT_A, |r| (r.read32(STS) >> 8) & 0xFFFF, |b| b > 0).ok_or_else(|| String::from("the TPM's burst count stayed 0"))?;
        Ok(burst as usize)
    }

    fn valid_sts(&mut self) -> Result<u32, String> {
        self.wait(TIMEOUT_C, |r| r.read32(STS), |s| s & STS_VALID != 0).ok_or_else(|| String::from("the TPM's status did not become valid"))
    }

    fn send_and_receive(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        if command.len() < 10 || command.len() > MESSAGE_MAX {
            return Err(format!("a command of {} bytes", command.len()));
        }
        // Ready for a command.
        self.registers.write32(STS, STS_COMMAND_READY);
        self.wait(TIMEOUT_B, |r| r.read32(STS), |s| s & STS_COMMAND_READY != 0).ok_or_else(|| String::from("the TPM did not become ready for a command"))?;
        // All but the last byte, by bursts; the TPM expects more.
        let (body, last) = command.split_at(command.len() - 1);
        let mut at = 0;
        while at < body.len() {
            let n = self.burst()?.min(body.len() - at);
            for &byte in &body[at..at + n] {
                self.registers.write8(DATA_FIFO, byte);
            }
            at += n;
            if self.valid_sts()? & STS_EXPECT == 0 {
                return Err(format!("the TPM expected no more after {at} of {} bytes", command.len()));
            }
        }
        self.burst()?;
        self.registers.write8(DATA_FIFO, last[0]);
        if self.valid_sts()? & STS_EXPECT != 0 {
            return Err(String::from("the TPM expected more after the whole command"));
        }
        // Go, and wait for the response.
        self.registers.write32(STS, STS_GO);
        let ready = |s: u32| s & (STS_VALID | STS_DATA_AVAIL) == STS_VALID | STS_DATA_AVAIL;
        self.wait(TIMEOUT_COMMAND, |r| r.read32(STS), ready).ok_or_else(|| String::from("the TPM gave no response in time"))?;
        // The header first, then as many bytes as it says.
        let mut response = Vec::with_capacity(64);
        let mut size = 10;
        while response.len() < size {
            let n = self.burst()?.min(size - response.len());
            for _ in 0..n {
                response.push(self.registers.read8(DATA_FIFO));
            }
            if response.len() == 10 && size == 10 {
                size = u32::from_be_bytes([response[2], response[3], response[4], response[5]]) as usize;
                if !(10..=MESSAGE_MAX).contains(&size) {
                    return Err(format!("a response of {size} bytes"));
                }
            }
            if response.len() < size && self.valid_sts()? & STS_DATA_AVAIL == 0 {
                return Err(format!("the response ended after {} of {size} bytes", response.len()));
            }
        }
        if self.valid_sts()? & STS_DATA_AVAIL != 0 {
            return Err(String::from("the TPM had more than its response's size"));
        }
        Ok(response)
    }
}

impl<R: Registers> Transport for Tis<R> {
    /// One command and its response, locality 0 asked for and given
    /// back around it; after an error too, the TPM is told to drop what
    /// it holds (commandReady), so the next command starts clean.
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        self.request_locality()?;
        let result = self.send_and_receive(command);
        self.registers.write32(STS, STS_COMMAND_READY);
        self.release_locality();
        result
    }
}
