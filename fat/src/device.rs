//! Where a FAT volume's sectors come from.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

/// Bytes in a device's sector. A volume's own sectors may be bigger (a
/// whole number of these), as its boot sector says.
pub const SECTOR: usize = 512;

/// Why the device could not do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceError {
    pub what: &'static str,
}

impl DeviceError {
    pub const fn new(what: &'static str) -> DeviceError {
        DeviceError { what }
    }
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.what)
    }
}

/// A disk, or a partition of one, in sectors of 512 bytes.
pub trait Sectors {
    /// How many sectors there are.
    fn sectors(&self) -> u64;
    /// Sectors `first`, `first + 1`, ... into `buffer`, whose length is a
    /// whole number of sectors.
    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError>;
    /// The same, written.
    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError>;
    /// Everything written so far, on the medium.
    fn flush(&mut self) -> Result<(), DeviceError>;
}

/// A disk in memory, for tests. `writes_left`, when set, is how many
/// sector writes succeed before the power goes: the rest fail.
pub struct MemDisk {
    pub bytes: Vec<u8>,
    pub writes_left: Option<usize>,
}

impl MemDisk {
    pub fn new(sectors: u64) -> MemDisk {
        MemDisk { bytes: vec![0; sectors as usize * SECTOR], writes_left: None }
    }
}

impl Sectors for MemDisk {
    fn sectors(&self) -> u64 {
        (self.bytes.len() / SECTOR) as u64
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let start = first as usize * SECTOR;
        let part = self.bytes.get(start..start + buffer.len()).ok_or(DeviceError::new("read past the end"))?;
        buffer.copy_from_slice(part);
        Ok(())
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let start = first as usize * SECTOR;
        if start + buffer.len() > self.bytes.len() {
            return Err(DeviceError::new("write past the end"));
        }
        for (n, sector) in buffer.chunks(SECTOR).enumerate() {
            if let Some(left) = self.writes_left.as_mut() {
                if *left == 0 {
                    return Err(DeviceError::new("simulated power loss"));
                }
                *left -= 1;
            }
            self.bytes[start + n * SECTOR..start + n * SECTOR + sector.len()].copy_from_slice(sector);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
