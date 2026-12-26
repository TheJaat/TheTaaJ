//! A monitor's EDID over DDC, through the display engine's own I2C
//! controller, GMBUS (Vol 2c GMBUS0-GMBUS5; Vol 12, "GMBUS Controller
//! Programming Interface"): for HDMI and DVI.
//!
//! A read, as the PRM describes it: pick the pin pair (GMBUS0), then one
//! command (GMBUS1) - "software ready", a STOP at the end, an index cycle
//! (the EDID's offset written first), the byte count, the slave address
//! 0x50 and "read" - then, four bytes at a time, wait for "hardware
//! ready" (GMBUS2) and take the data (GMBUS3, lowest byte first); a NAK
//! (no monitor) ends it, cleared by SW_CLR_INT. Then wait for the bus to
//! be idle, and leave the pins unselected (GMBUS0 = 0).

use super::regs::{gmbus, GMBUS0, GMBUS1, GMBUS2, GMBUS3, GMBUS4};
use super::{wait_for, Registers};

/// EDID's I2C address (VESA E-DDC).
pub const EDID_ADDRESS: u8 = 0x50;
/// How long a byte may take: at 100 kHz, four bytes are under half a
/// millisecond; the PRM's GMBUS timeouts are tens of milliseconds.
const WAIT_US: u64 = 50_000;

/// Why a read ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No device answered (NAK): no monitor, or not on these pins.
    Nak,
    /// The controller did not finish.
    Timeout,
    /// More bytes than the 8-bit index reaches from the offset asked:
    /// nothing read, no cycle started.
    PastIndex,
}

/// Reads `out.len()` bytes (at most 256: an 8-bit index) from `offset` of
/// the EDID on pin pair `pin`.
pub fn read_edid<R: Registers>(r: &mut R, pin: u8, offset: u8, out: &mut [u8]) -> Result<(), Error> {
    if out.len() > 256 - usize::from(offset) {
        return Err(Error::PastIndex);
    }
    let result = transfer(r, pin, offset, out);
    if result.is_err() {
        // Clear the NAK or the stuck cycle: SW_CLR_INT set, then clear
        // (the PRM's recovery).
        r.write(GMBUS1, gmbus::SW_CLR_INT);
        r.write(GMBUS1, 0);
    }
    r.write(GMBUS0, 0);
    result
}

fn transfer<R: Registers>(r: &mut R, pin: u8, offset: u8, out: &mut [u8]) -> Result<(), Error> {
    if out.is_empty() {
        return Ok(());
    }
    // No interrupts: polled.
    r.write(GMBUS4, 0);
    r.write(GMBUS0, gmbus::RATE_100K | u32::from(pin & 7));
    r.write(
        GMBUS1,
        gmbus::SW_RDY | gmbus::CYCLE_STOP | gmbus::CYCLE_INDEX | gmbus::CYCLE_WAIT | gmbus::count(out.len() as u32) | gmbus::index(offset) | gmbus::address(EDID_ADDRESS, true),
    );
    for chunk in out.chunks_mut(4) {
        ready(r)?;
        let word = r.read(GMBUS3).to_le_bytes();
        chunk.copy_from_slice(&word[..chunk.len()]);
    }
    // The STOP sent: the bus idle again.
    if !wait_for(r, GMBUS2, gmbus::ACTIVE, 0, WAIT_US) {
        return Err(Error::Timeout);
    }
    Ok(())
}

/// Waits for GMBUS2's HW_RDY (data ready), or a NAK.
fn ready<R: Registers>(r: &mut R) -> Result<(), Error> {
    let start = r.now_us();
    loop {
        let status = r.read(GMBUS2);
        if status & gmbus::NAK != 0 {
            return Err(Error::Nak);
        }
        if status & gmbus::HW_RDY != 0 {
            return Ok(());
        }
        if r.now_us().saturating_sub(start) > WAIT_US {
            return Err(Error::Timeout);
        }
        r.delay_us(10);
    }
}

/// The EDID on pin pair `pin`: its base block and, if it says it has one,
/// the first extension (256 bytes at most over one 8-bit index: a second
/// extension needs E-DDC's segment pointer, not used in this step). None
/// if nothing answers.
pub fn edid<R: Registers>(r: &mut R, pin: u8) -> Option<([u8; 256], usize)> {
    let mut bytes = [0u8; 256];
    read_edid(r, pin, 0, &mut bytes[..128]).ok()?;
    if bytes[126] == 0 {
        return Some((bytes, 128));
    }
    match read_edid(r, pin, 128, &mut bytes[128..]) {
        Ok(()) => Some((bytes, 256)),
        Err(_) => Some((bytes, 128)),
    }
}
