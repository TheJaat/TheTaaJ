//! HID over I2C (Microsoft, "HID over I2C Protocol Specification" 1.0):
//! a HID device as an I2C device with a few 16-bit "registers".
//!
//! ACPI says where it is: the I2C address (`_CRS`'s I2cSerialBus), and
//! the register of its HID descriptor (`_DSM` with the HID-over-I2C
//! GUID, function 1). The descriptor - 30 bytes - names the others: the
//! report descriptor's register and length, the input register (read to
//! get a report: its length first, 2 bytes), the command and data
//! registers (commands: RESET, GET_REPORT, SET_REPORT, SET_POWER), the
//! vendor and product.
//!
//! A register is "read" by writing its two bytes, then reading with a
//! repeated start; the input register is read plainly (no write first).

/// The I2C bus, as this module needs it.
pub trait Bus {
    /// Writes `write` to the device at `address`, then - if `read` is not
    /// empty - reads `read.len()` bytes after a repeated start.
    fn transfer(&mut self, address: u16, write: &[u8], read: &mut [u8]) -> Result<(), Failure>;
    /// Waits `ticks` (100 a second).
    fn wait(&mut self, ticks: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Nobody answered at the address (the controller's abort: no ACK).
    NoDevice,
    /// The controller aborted for another reason (its abort source).
    Aborted(u32),
    TimedOut,
    /// The HID descriptor is not one (its length or version is wrong).
    BadDescriptor,
    /// A report longer than the device said reports are.
    TooLong(u16),
}

/// The HID descriptor (section 5.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HidDescriptor {
    pub version: u16,
    pub report_descriptor_length: u16,
    pub report_descriptor_register: u16,
    pub input_register: u16,
    pub max_input_length: u16,
    pub output_register: u16,
    pub max_output_length: u16,
    pub command_register: u16,
    pub data_register: u16,
    pub vendor: u16,
    pub product: u16,
    pub device_version: u16,
}

pub const HID_DESCRIPTOR_LENGTH: usize = 30;

impl HidDescriptor {
    pub fn parse(b: &[u8]) -> Result<HidDescriptor, Failure> {
        let word = |at: usize| b.get(at..at + 2).map(|w| u16::from_le_bytes([w[0], w[1]]));
        let field = |at| word(at).ok_or(Failure::BadDescriptor);
        if field(0)? as usize != HID_DESCRIPTOR_LENGTH || field(2)? != 0x0100 {
            return Err(Failure::BadDescriptor);
        }
        Ok(HidDescriptor {
            version: field(2)?,
            report_descriptor_length: field(4)?,
            report_descriptor_register: field(6)?,
            input_register: field(8)?,
            max_input_length: field(10)?,
            output_register: field(12)?,
            max_output_length: field(14)?,
            command_register: field(16)?,
            data_register: field(18)?,
            vendor: field(20)?,
            product: field(22)?,
            device_version: field(24)?,
        })
    }
}

/// Command opcodes (section 7.2).
pub mod opcode {
    pub const RESET: u8 = 0x1;
    pub const GET_REPORT: u8 = 0x2;
    pub const SET_REPORT: u8 = 0x3;
    pub const SET_POWER: u8 = 0x8;
}

/// A report's type, in a command: a feature report.
pub const REPORT_FEATURE: u8 = 3;
/// The longest feature report `Device::set_feature` sends.
pub const FEATURE_MAX: usize = 32;

/// SET_POWER's states.
pub const POWER_ON: u8 = 0;
pub const POWER_SLEEP: u8 = 1;

/// A command's bytes: the command register, then the report type and ID
/// (an ID of 15 or more goes in a third byte, after a 15 in the
/// nibble), then the opcode. Returns how many bytes.
pub fn command(register: u16, opcode: u8, report_type: u8, report_id: u8, out: &mut [u8; 5]) -> usize {
    let [lo, hi] = register.to_le_bytes();
    out[0] = lo;
    out[1] = hi;
    if report_id >= 15 {
        out[2] = report_type << 4 | 0xF;
        out[3] = opcode;
        out[4] = report_id;
        5
    } else {
        out[2] = report_type << 4 | report_id;
        out[3] = opcode;
        4
    }
}

/// A HID-over-I2C device, its descriptor read.
pub struct Device<B: Bus> {
    pub bus: B,
    pub address: u16,
    pub descriptor: HidDescriptor,
}

/// How long RESET may take before the device says it is done (the
/// specification: 5 s at most; devices take well under a second).
pub const RESET_WAIT: u64 = 500;

impl<B: Bus> Device<B> {
    /// Reads the HID descriptor from `register` (ACPI's `_DSM`), powers
    /// the device on and resets it, and waits for its reset to complete
    /// (an input report of length 0).
    pub fn start(mut bus: B, address: u16, register: u16) -> Result<Device<B>, Failure> {
        let mut bytes = [0u8; HID_DESCRIPTOR_LENGTH];
        bus.transfer(address, &register.to_le_bytes(), &mut bytes)?;
        let descriptor = HidDescriptor::parse(&bytes)?;
        let mut device = Device { bus, address, descriptor };
        device.command(opcode::SET_POWER, 0, POWER_ON)?;
        device.command(opcode::RESET, 0, 0)?;
        // The reset's end: the input register's length is 0. Devices
        // also raise their interrupt for it; this reads until it is seen.
        let mut waited = 0;
        loop {
            let mut length = [0u8; 2];
            device.bus.transfer(address, &[], &mut length)?;
            if length == [0, 0] {
                return Ok(device);
            }
            if waited >= RESET_WAIT {
                return Err(Failure::TimedOut);
            }
            device.bus.wait(1);
            waited += 1;
        }
    }

    /// A command with no data: SET_POWER (its state in the low bits),
    /// RESET.
    pub fn command(&mut self, opcode: u8, report_type: u8, low: u8) -> Result<(), Failure> {
        let mut bytes = [0u8; 5];
        let n = command(self.descriptor.command_register, opcode, report_type, low, &mut bytes);
        self.bus.transfer(self.address, &bytes[..n], &mut [])
    }

    /// SET_REPORT of a feature report (i2c-hid-1: the touchpad's Input
    /// Mode, `touchpad::input_mode_report`): `report` as the descriptor
    /// lays it out - its ID's byte first when `id` is not 0. The command,
    /// then the data register, the length (itself counted), the ID if
    /// any and the report's data - as Linux's i2c-hid sends it.
    pub fn set_feature(&mut self, id: u8, report: &[u8]) -> Result<(), Failure> {
        let data = if id != 0 { report.get(1..).unwrap_or(&[]) } else { report };
        let mut bytes = [0u8; 5 + 2 + 2 + 1 + FEATURE_MAX];
        if data.len() > FEATURE_MAX {
            return Err(Failure::TooLong(data.len() as u16));
        }
        let mut head = [0u8; 5];
        let mut n = command(self.descriptor.command_register, opcode::SET_REPORT, REPORT_FEATURE, id, &mut head);
        bytes[..n].copy_from_slice(&head[..n]);
        bytes[n..n + 2].copy_from_slice(&self.descriptor.data_register.to_le_bytes());
        n += 2;
        let length = 2 + usize::from(id != 0) + data.len();
        bytes[n..n + 2].copy_from_slice(&(length as u16).to_le_bytes());
        n += 2;
        if id != 0 {
            bytes[n] = id;
            n += 1;
        }
        bytes[n..n + data.len()].copy_from_slice(data);
        n += data.len();
        self.bus.transfer(self.address, &bytes[..n], &mut [])
    }

    /// The report descriptor, into `into` (at least its length).
    pub fn report_descriptor<'a>(&mut self, into: &'a mut [u8]) -> Result<&'a [u8], Failure> {
        let length = usize::from(self.descriptor.report_descriptor_length);
        if into.len() < length {
            return Err(Failure::TooLong(self.descriptor.report_descriptor_length));
        }
        let register = self.descriptor.report_descriptor_register.to_le_bytes();
        self.bus.transfer(self.address, &register, &mut into[..length])?;
        Ok(&into[..length])
    }

    /// The next input report, into `into` (max_input_length bytes at
    /// least): the report without its 2-byte length, or an empty slice if
    /// the device had nothing (length 0 - also what follows a reset).
    pub fn input<'a>(&mut self, into: &'a mut [u8]) -> Result<&'a [u8], Failure> {
        let most = usize::from(self.descriptor.max_input_length);
        if into.len() < most || most < 2 {
            return Err(Failure::TooLong(self.descriptor.max_input_length));
        }
        self.bus.transfer(self.address, &[], &mut into[..most])?;
        let length = usize::from(u16::from_le_bytes([into[0], into[1]]));
        match length {
            0 | 2 => Ok(&into[2..2]),
            n if n > most => Err(Failure::TooLong(n as u16)),
            n => Ok(&into[2..n]),
        }
    }
}
