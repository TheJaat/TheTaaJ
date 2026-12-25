//! The Synopsys DesignWare I2C controller (DW_apb_i2c): the I2C bus of
//! Intel's and AMD's laptop chipsets, where the touchpad is. ACPI names
//! it (`INT33C2`/`INT33C3`, `INT3432`/`INT3433`, `INT34B*`, `AMDI0010`,
//! ...); on Intel since Skylake it is also a PCI function (the "Serial
//! IO" I2C controllers, class 0C.80) with the same registers in BAR 0.
//!
//! As master: the target's address in IC_TAR, then each byte to send and
//! each byte to receive as a command in IC_DATA_CMD - bit 8 "read", bit
//! 9 "stop after this one", bit 10 "a repeated start before this one" -
//! through a FIFO of a few to 64 entries; what is read comes back through
//! another. A target that does not answer its address makes the
//! controller abort the transfer (TX_ABRT, with the reason in
//! IC_TX_ABRT_SOURCE). The driver polls: the touchpad's own interrupt is
//! a GPIO line, not this controller's.

use crate::i2c::{Bus, Failure};

pub mod reg {
    pub const CON: usize = 0x00;
    pub const TAR: usize = 0x04;
    pub const DATA_CMD: usize = 0x10;
    pub const SS_SCL_HCNT: usize = 0x14;
    pub const SS_SCL_LCNT: usize = 0x18;
    pub const FS_SCL_HCNT: usize = 0x1C;
    pub const FS_SCL_LCNT: usize = 0x20;
    pub const INTR_MASK: usize = 0x30;
    pub const RAW_INTR_STAT: usize = 0x34;
    pub const RX_TL: usize = 0x38;
    pub const TX_TL: usize = 0x3C;
    pub const CLR_INTR: usize = 0x40;
    pub const CLR_TX_ABRT: usize = 0x54;
    pub const CLR_STOP_DET: usize = 0x60;
    pub const ENABLE: usize = 0x6C;
    pub const STATUS: usize = 0x70;
    pub const TXFLR: usize = 0x74;
    pub const RXFLR: usize = 0x78;
    pub const SDA_HOLD: usize = 0x7C;
    pub const TX_ABRT_SOURCE: usize = 0x80;
    pub const ENABLE_STATUS: usize = 0x9C;
    pub const COMP_PARAM_1: usize = 0xF4;
    pub const COMP_TYPE: usize = 0xFC;

    /// IC_CON: master, the speed (1 standard, 2 fast), repeated starts
    /// allowed, the slave side off.
    pub const CON_MASTER: u32 = 1 << 0;
    pub const CON_SPEED_STANDARD: u32 = 1 << 1;
    pub const CON_SPEED_FAST: u32 = 2 << 1;
    pub const CON_RESTART: u32 = 1 << 5;
    pub const CON_SLAVE_OFF: u32 = 1 << 6;

    /// IC_DATA_CMD's command bits.
    pub const CMD_READ: u32 = 1 << 8;
    pub const CMD_STOP: u32 = 1 << 9;
    pub const CMD_RESTART: u32 = 1 << 10;

    /// IC_RAW_INTR_STAT: a transfer aborted; the stop condition seen.
    pub const TX_ABRT: u32 = 1 << 6;
    pub const STOP_DET: u32 = 1 << 9;

    /// IC_TX_ABRT_SOURCE: no ACK for the address (7-bit, 10-bit's two
    /// bytes).
    pub const ABRT_ADDRESS_NOACK: u32 = 0b1111;

    /// IC_STATUS: activity.
    pub const STATUS_ACTIVITY: u32 = 1 << 0;

    /// What IC_COMP_TYPE reads on every DesignWare I2C controller: "DW"
    /// and 0x0140.
    pub const DESIGNWARE: u32 = 0x4457_0140;
}

/// The controller's registers and the time.
pub trait Registers {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
    /// Gives the CPU away for a moment (polling).
    fn pause(&mut self);
    /// Ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// How long a transfer may stand still: 100 ms (a touchpad's report is
/// a few dozen bytes: 1 ms at 400 kHz).
pub const TRANSFER_WAIT: u64 = 10;

/// The bus's speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// 100 kHz.
    Standard,
    /// 400 kHz: what touchpads are on.
    Fast,
}

/// The SCL high and low counts for `speed` from the controller's input
/// clock (`clock_khz`): the I2C specification's least high and low times
/// (standard 4.0 and 4.7 us, fast 0.6 and 1.3 us), rounded up, with
/// Linux's margins for the rise and fall times (0.3 us).
pub fn scl_counts(clock_khz: u32, speed: Speed) -> (u32, u32) {
    let (high_ns, low_ns) = match speed {
        Speed::Standard => (4000 + 300, 4700 + 300),
        Speed::Fast => (600 + 300, 1300 + 300),
    };
    let count = |ns: u32| (u64::from(clock_khz) * u64::from(ns)).div_ceil(1_000_000) as u32;
    // The controller adds a few cycles to the high count itself (the
    // spike filter and the fixed 7): taken back, never below 6.
    (count(high_ns).saturating_sub(8).max(6), count(low_ns).saturating_sub(1).max(8))
}

/// The SCL high and low counts for both speeds, and the SDA hold time
/// (None: the controller's own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub standard: (u32, u32),
    pub fast: (u32, u32),
    pub sda_hold: Option<u32>,
}

/// Intel's LPSS ("Serial IO") I2C controllers on PCI (i2c-hid-1): the
/// DesignWare registers in BAR 0, and Intel's own after them.
pub mod lpss {
    /// Intel's.
    pub const VENDOR: u16 = 0x8086;
    /// The private registers, in BAR 0 after the DesignWare ones.
    pub const PRIVATE: usize = 0x200;
    /// Their reset register: the controller (bits 0-1) and its DMA (bit
    /// 2) held in reset while 0 - as the firmware may leave it, and as
    /// Linux's intel-lpss lets go of it before anything else.
    pub const RESETS: usize = PRIVATE + 0x04;
    pub const RESETS_RELEASED: u32 = 0b111;

    /// The I2C functions by device ID, with the controller's input clock
    /// where it is known for the chipset (as Linux's intel-lpss-pci
    /// keeps it): Sunrise Point and Kaby Lake's PCH 120 MHz, Broxton's
    /// 133 MHz, Cannon Point and Comet Lake's 216 MHz. The rest (Ice
    /// Lake and later) are listed without one: their firmware gives the
    /// counts (`FMCN`), or the highest clock here is assumed - the bus
    /// then runs no faster than asked, only slower.
    pub const DEVICES: &[(u16, Option<u32>)] = &[
        // Sunrise Point-LP and -H, Kaby Lake-H.
        (0x9d60, Some(120_000)), (0x9d61, Some(120_000)), (0x9d62, Some(120_000)), (0x9d63, Some(120_000)), (0x9d64, Some(120_000)), (0x9d65, Some(120_000)),
        (0xa160, Some(120_000)), (0xa161, Some(120_000)), (0xa162, Some(120_000)),
        (0xa2e0, Some(120_000)), (0xa2e1, Some(120_000)), (0xa2e2, Some(120_000)), (0xa2e3, Some(120_000)),
        // Broxton.
        (0x5aac, Some(133_000)), (0x5aae, Some(133_000)), (0x5ab0, Some(133_000)), (0x5ab2, Some(133_000)), (0x5ab4, Some(133_000)), (0x5ab6, Some(133_000)), (0x5ab8, Some(133_000)), (0x5aba, Some(133_000)),
        // Cannon Point-LP and -H, Comet Lake-LP.
        (0x9de8, Some(216_000)), (0x9de9, Some(216_000)), (0x9dea, Some(216_000)), (0x9deb, Some(216_000)), (0x9dc5, Some(216_000)), (0x9dc6, Some(216_000)),
        (0xa368, Some(216_000)), (0xa369, Some(216_000)), (0xa36a, Some(216_000)), (0xa36b, Some(216_000)),
        (0x02e8, Some(216_000)), (0x02e9, Some(216_000)), (0x02ea, Some(216_000)), (0x02eb, Some(216_000)), (0x02c5, Some(216_000)), (0x02c6, Some(216_000)),
        // Ice Lake-LP, Tiger Lake-LP and -H, Alder Lake-P and -S, Meteor Lake-P.
        (0x34e8, None), (0x34e9, None), (0x34ea, None), (0x34eb, None), (0x34c5, None), (0x34c6, None),
        (0xa0e8, None), (0xa0e9, None), (0xa0ea, None), (0xa0eb, None), (0xa0c5, None), (0xa0c6, None),
        (0x43e8, None), (0x43e9, None), (0x43ea, None), (0x43eb, None), (0x43ad, None), (0x43ae, None), (0x43d8, None),
        (0x51e8, None), (0x51e9, None), (0x51ea, None), (0x51eb, None), (0x51c5, None), (0x51c6, None),
        (0x7acc, None), (0x7acd, None), (0x7ace, None), (0x7acf, None), (0x7afc, None), (0x7afd, None),
        (0x7e50, None), (0x7e51, None), (0x7e78, None), (0x7e79, None), (0x7e7a, None), (0x7e7b, None),
    ];

    /// Their device IDs alone, for the device table (devices::DRIVERS).
    pub const IDS: [u16; DEVICES.len()] = {
        let mut ids = [0; DEVICES.len()];
        let mut n = 0;
        while n < DEVICES.len() {
            ids[n] = DEVICES[n].0;
            n += 1;
        }
        ids
    };

    /// The highest input clock above: assumed where none is known.
    pub const CLOCK_UNKNOWN_KHZ: u32 = 216_000;

    /// Whether `device` is one of them.
    pub fn is_i2c(device: u16) -> bool {
        DEVICES.iter().any(|&(d, _)| d == device)
    }

    /// Its input clock in kHz: the chipset's, or CLOCK_UNKNOWN_KHZ.
    pub fn clock_khz(device: u16) -> u32 {
        DEVICES.iter().find(|&&(d, _)| d == device).and_then(|&(_, clock)| clock).unwrap_or(CLOCK_UNKNOWN_KHZ)
    }
}

/// AMD's FCH I2C controllers (k220-k245-1): ACPI-only devices - their
/// registers (the DesignWare ones from 0, nothing of Intel's private
/// ones after them: no reset to let go of) and interrupt are in their
/// `_CRS`, with no PCI function. Their input clock is the FCH's, as
/// Linux's acpi_apd gives it.
pub mod amd {
    /// The controllers by ACPI ID, with the input clock in kHz where it
    /// is known; else the firmware gives the counts (`FMCN`), or the
    /// highest clock is assumed (lpss::CLOCK_UNKNOWN_KHZ) - the bus then
    /// runs no faster than asked, only slower.
    pub const DEVICES: &[(&str, Option<u32>)] = &[("AMD0010", Some(133_000)), ("AMDI0010", Some(150_000)), ("AMDI0510", None)];

    /// A controller the PSP (AMD's security processor) drives too,
    /// taking the bus by a semaphore asked through its mailbox (Linux's
    /// i2c-designware-amdpsp): not driven here - both at once would
    /// garble each other's transfers.
    pub const SHARED_WITH_PSP: &[&str] = &["AMDI0019"];

    /// Whether `hid` is one of them (not one shared with the PSP).
    pub fn is_i2c(hid: &str) -> bool {
        DEVICES.iter().any(|&(id, _)| id == hid)
    }

    /// Its input clock in kHz: the FCH's, or lpss::CLOCK_UNKNOWN_KHZ.
    pub fn clock_khz(hid: &str) -> u32 {
        DEVICES.iter().find(|&&(id, _)| id == hid).and_then(|&(_, clock)| clock).unwrap_or(super::lpss::CLOCK_UNKNOWN_KHZ)
    }
}

/// A DesignWare controller, set up as master.
pub struct Controller<R: Registers> {
    pub registers: R,
    tx_depth: u32,
    rx_depth: u32,
}

impl<R: Registers> Controller<R> {
    /// Checks the controller is one, and sets it up: off, master at
    /// `speed`, its SCL counts from `clock_khz` (ACPI's or the chipset's:
    /// 100 MHz, 133 MHz, 216 MHz...), polled.
    pub fn start(registers: R, clock_khz: u32, speed: Speed) -> Result<Controller<R>, &'static str> {
        let counts = Counts { standard: scl_counts(clock_khz, Speed::Standard), fast: scl_counts(clock_khz, Speed::Fast), sda_hold: None };
        Controller::start_counted(registers, counts, speed)
    }

    /// As `start`, with the SCL counts given (i2c-hid-1): the firmware's
    /// own, from ACPI's `SSCN` and `FMCN` - what Linux takes over the
    /// clock it would work them out from, since the board's rise and
    /// fall times are in them.
    pub fn start_counted(mut registers: R, counts: Counts, speed: Speed) -> Result<Controller<R>, &'static str> {
        if registers.read(reg::COMP_TYPE) != reg::DESIGNWARE {
            return Err("not a DesignWare I2C controller");
        }
        let parameters = registers.read(reg::COMP_PARAM_1);
        // FIFO depths minus one, in bits 23:16 (TX) and 15:8 (RX); a
        // controller without the parameter register reads 0: 1-entry FIFOs
        // would do, slowly.
        let tx_depth = ((parameters >> 16) & 0xFF) + 1;
        let rx_depth = ((parameters >> 8) & 0xFF) + 1;
        let mut controller = Controller { registers, tx_depth, rx_depth };
        controller.disable()?;
        controller.registers.write(reg::SS_SCL_HCNT, counts.standard.0);
        controller.registers.write(reg::SS_SCL_LCNT, counts.standard.1);
        controller.registers.write(reg::FS_SCL_HCNT, counts.fast.0);
        controller.registers.write(reg::FS_SCL_LCNT, counts.fast.1);
        if let Some(hold) = counts.sda_hold.filter(|&h| h != 0) {
            controller.registers.write(reg::SDA_HOLD, hold);
        }
        let speed = match speed {
            Speed::Standard => reg::CON_SPEED_STANDARD,
            Speed::Fast => reg::CON_SPEED_FAST,
        };
        controller.registers.write(reg::CON, reg::CON_MASTER | speed | reg::CON_RESTART | reg::CON_SLAVE_OFF);
        controller.registers.write(reg::TX_TL, 0);
        controller.registers.write(reg::RX_TL, 0);
        controller.registers.write(reg::INTR_MASK, 0);
        let _ = controller.registers.read(reg::CLR_INTR);
        Ok(controller)
    }

    /// The FIFOs' depths.
    pub fn depths(&self) -> (u32, u32) {
        (self.tx_depth, self.rx_depth)
    }

    fn disable(&mut self) -> Result<(), &'static str> {
        self.registers.write(reg::ENABLE, 0);
        let start = self.registers.ticks();
        while self.registers.read(reg::ENABLE_STATUS) & 1 != 0 {
            if self.registers.ticks() - start > TRANSFER_WAIT {
                return Err("the controller would not stop");
            }
            self.registers.pause();
        }
        Ok(())
    }
}

impl<R: Registers> Bus for Controller<R> {
    fn transfer(&mut self, address: u16, write: &[u8], read: &mut [u8]) -> Result<(), Failure> {
        // The target is set with the controller off.
        self.disable().map_err(|_| Failure::TimedOut)?;
        self.registers.write(reg::TAR, u32::from(address & 0x3FF));
        self.registers.write(reg::ENABLE, 1);
        let _ = self.registers.read(reg::CLR_INTR);

        let total = write.len() + read.len();
        let (mut sent, mut received) = (0, 0);
        let mut start = self.registers.ticks();
        loop {
            let before = (sent, received);
            // Commands in, as far as the TX FIFO has room and the RX FIFO
            // will have room for what they read.
            while sent < total && self.registers.read(reg::TXFLR) < self.tx_depth {
                let in_flight_reads = sent.saturating_sub(write.len()) - received;
                let mut command = if sent < write.len() {
                    u32::from(write[sent])
                } else {
                    if in_flight_reads as u32 >= self.rx_depth {
                        break;
                    }
                    let mut c = reg::CMD_READ;
                    if sent == write.len() && !write.is_empty() {
                        c |= reg::CMD_RESTART;
                    }
                    c
                };
                if sent + 1 == total {
                    command |= reg::CMD_STOP;
                }
                self.registers.write(reg::DATA_CMD, command);
                sent += 1;
            }
            while received < read.len() && self.registers.read(reg::RXFLR) > 0 {
                read[received] = self.registers.read(reg::DATA_CMD) as u8;
                received += 1;
            }
            let raw = self.registers.read(reg::RAW_INTR_STAT);
            if raw & reg::TX_ABRT != 0 {
                let source = self.registers.read(reg::TX_ABRT_SOURCE);
                let _ = self.registers.read(reg::CLR_TX_ABRT);
                return Err(if source & reg::ABRT_ADDRESS_NOACK != 0 { Failure::NoDevice } else { Failure::Aborted(source) });
            }
            if sent == total && received == read.len() && raw & reg::STOP_DET != 0 {
                let _ = self.registers.read(reg::CLR_STOP_DET);
                return Ok(());
            }
            // The limit is on standing still, not on the whole transfer:
            // a long read (a report descriptor of hundreds of bytes)
            // goes on as long as bytes move.
            if (sent, received) != before {
                start = self.registers.ticks();
                continue;
            }
            if self.registers.ticks() - start > TRANSFER_WAIT {
                return Err(Failure::TimedOut);
            }
            self.registers.pause();
        }
    }

    fn wait(&mut self, ticks: u64) {
        let until = self.registers.ticks() + ticks;
        while self.registers.ticks() < until {
            self.registers.pause();
        }
    }
}
