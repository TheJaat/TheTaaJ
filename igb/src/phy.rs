//! What the driver shares with the card's firmware - the PHY and the NVM,
//! behind the software/firmware semaphore - and the PHY itself: its MII
//! registers, reached through MDIC, and its autonegotiation.

use crate::reg;
use e1000::Bus;

/// How long each half of taking SWSM may take, in ticks (Linux waits
/// the NVM's word count times 50 us; 100 ms here).
pub const SWSM_WAIT: u64 = 10;
/// How many times a resource's bit is looked at, a pause apart, before
/// it is given up on (Linux: 200 times, 5 ms apart).
pub const SYNC_TRIES: u32 = 200;

/// Why a resource the firmware shares could not be had - never forced:
/// the firmware may be using it (a BMC on the same PHY).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    /// SWSM.SMBI never came free.
    Smbi,
    /// SWSM.SWESMBI would not stick.
    Swesmbi,
    /// The resource's bit stayed set: SW_FW_SYNC as last read.
    Held(u32),
}

/// SWSM taken (SMBI, then SWESMBI), or why not. Released by `put_swsm`.
fn get_swsm<B: Bus>(bus: &mut B) -> Result<(), Busy> {
    let deadline = bus.ticks() + SWSM_WAIT;
    // A read that finds SMBI clear sets it, and it is ours.
    while bus.read(reg::SWSM) & reg::SWSM_SMBI != 0 {
        if bus.ticks() >= deadline {
            return Err(Busy::Smbi);
        }
        bus.pause();
    }
    let deadline = bus.ticks() + SWSM_WAIT;
    loop {
        let swsm = bus.read(reg::SWSM);
        bus.write(reg::SWSM, swsm | reg::SWSM_SWESMBI);
        if bus.read(reg::SWSM) & reg::SWSM_SWESMBI != 0 {
            return Ok(());
        }
        if bus.ticks() >= deadline {
            put_swsm(bus);
            return Err(Busy::Swesmbi);
        }
        bus.pause();
    }
}

fn put_swsm<B: Bus>(bus: &mut B) {
    let swsm = bus.read(reg::SWSM);
    bus.write(reg::SWSM, swsm & !(reg::SWSM_SMBI | reg::SWSM_SWESMBI));
}

/// Runs `work` holding resource `mask` (reg::SWFW_EEP, reg::swfw_phy),
/// as Linux's `igb_acquire_swfw_sync_82575`: SWSM taken, the bit free in
/// both halves (software's and firmware's) set in software's, SWSM given
/// back; a pause and again, SYNC_TRIES times. Never forced. The bit is
/// given back after `work`, whatever it returned.
pub fn with_sync<B: Bus, T>(bus: &mut B, mask: u32, work: impl FnOnce(&mut B) -> T) -> Result<T, Busy> {
    with_sync_tries(bus, mask, SYNC_TRIES, work)
}

/// `with_sync` with at most `most` tries (at least one): a look at the
/// PHY while serving (the link line's negotiation) gives up at once
/// rather than hold the service for SYNC_TRIES pauses (two seconds).
pub fn with_sync_tries<B: Bus, T>(bus: &mut B, mask: u32, most: u32, work: impl FnOnce(&mut B) -> T) -> Result<T, Busy> {
    let mut tries = 0;
    loop {
        get_swsm(bus)?;
        let sync = bus.read(reg::SW_FW_SYNC);
        if sync & (mask | mask << 16) == 0 {
            bus.write(reg::SW_FW_SYNC, sync | mask);
            put_swsm(bus);
            break;
        }
        put_swsm(bus);
        tries += 1;
        if tries >= most.max(1) {
            // Only the bits that stopped us: ours in either half.
            return Err(Busy::Held(sync & (mask | mask << 16)));
        }
        bus.pause();
    }
    let result = work(bus);
    // A quick access gives up as quickly giving back: one SWSM wait
    // (the design review's round 2).
    let _ = release(bus, mask, if most <= 1 { 1 } else { RELEASE_TRIES });
    Ok(result)
}

impl core::fmt::Display for Busy {
    /// Whose the bit is: the firmware's half (bits 31:16), or software's.
    /// Software's set is a driver's before this one: its give-back found
    /// SWSM never free, and left it rather than force it. A reset may
    /// not clear it (Linux's I210 "clear the semaphore once" exists for
    /// bits left so), in which case the card stays refused until the
    /// power goes.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Busy::Smbi => write!(f, "SWSM.SMBI stayed taken"),
            Busy::Swesmbi => write!(f, "SWSM.SWESMBI stayed taken"),
            Busy::Held(sync) if sync & 0xFFFF != 0 => write!(f, "a driver before this one left its bit set in SW_FW_SYNC ({sync:#010x})"),
            Busy::Held(sync) => write!(f, "the firmware holds it (SW_FW_SYNC {sync:#010x})"),
        }
    }
}

/// How many times SWSM is asked for to give a bit back, each a wait of
/// at most SWSM_WAIT.
pub const RELEASE_TRIES: u32 = 10;

/// Gives bit `mask` back, holding SWSM as Linux does
/// (`igb_release_swfw_sync_82575` spins for it). SWSM is asked for at
/// most RELEASE_TRIES times; if it never comes the bit is left set
/// (false): writing SW_FW_SYNC without SWSM could wipe a bit the
/// firmware sets in the same moment - forcing it - and a firmware that
/// holds SWSM that long is stuck anyway. The bit left set shuts this
/// driver out of the resource (the next `with_sync` says Held), not the
/// firmware, which sees only its own bits.
fn release<B: Bus>(bus: &mut B, mask: u32, tries: u32) -> bool {
    for _ in 0..tries {
        if get_swsm(bus).is_ok() {
            let sync = bus.read(reg::SW_FW_SYNC);
            bus.write(reg::SW_FW_SYNC, sync & !mask);
            put_swsm(bus);
            return true;
        }
    }
    false
}

/// The internal PHY's address on MDIO - on every card of the family
/// (QEMU's igb answers no other: MDIC.ERROR).
pub const ADDRESS: u32 = 1;

/// Why the PHY could not be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhyError {
    /// The semaphore: the firmware holds the PHY.
    Busy(Busy),
    /// The transaction did not end, ended with ERROR, or answered for
    /// another register.
    Mdi,
}

/// MII registers and bits besides e1000's `pch::phy_reg` ones.
pub mod mii {
    pub use e1000::pch::phy_reg::{ADVERTISE_1000FULL, ADVERTISE_1000HALF, ADVERTISE_100FULL, ADVERTISE_100HALF, ADVERTISE_10FULL, ADVERTISE_10HALF, ADVERTISE_PAUSE_ASYM, ADVERTISE_PAUSE_CAP, BMCR_ANENABLE, BMCR_ANRESTART, BMSR_LSTATUS, MII_ADVERTISE, MII_BMCR, MII_BMSR, MII_CTRL1000};
    pub const MII_LPA: u32 = 5;
    pub const MII_STAT1000: u32 = 10;
    pub const BMCR_ISOLATE: u16 = 0x0400;
    pub const BMCR_PDOWN: u16 = 0x0800;
    pub const BMSR_ANEGCAPABLE: u16 = 0x0008;
    pub const BMSR_RFAULT: u16 = 0x0010;
    pub const BMSR_ANEGCOMPLETE: u16 = 0x0020;
    /// STAT1000: the partner advertises 1000 half, 1000 full.
    pub const LPA_1000HALF: u16 = 0x0400;
    pub const LPA_1000FULL: u16 = 0x0800;
    /// What is advertised: every 10 and 100 mode, no pause (the MAC's
    /// flow control is not set up); and 1000 full - Intel's MACs do not
    /// do 1000 half.
    pub const ADVERTISED: u16 = ADVERTISE_10HALF | ADVERTISE_10FULL | ADVERTISE_100HALF | ADVERTISE_100FULL;
}

/// The PHY, through MDIC, each access holding its semaphore.
#[derive(Clone, Copy, Debug)]
pub struct Phy {
    /// This function's bit in SW_FW_SYNC.
    pub mask: u32,
    /// Tries for the semaphore on each access: SYNC_TRIES while
    /// starting; one while serving (`quick`).
    pub tries: u32,
}

impl Phy {
    pub fn new(function: u8) -> Phy {
        Phy { mask: reg::swfw_phy(function), tries: SYNC_TRIES }
    }

    /// The same PHY, each access trying for the semaphore once: for
    /// looks while serving, which must not stop the service for seconds
    /// while the firmware holds the PHY.
    pub fn quick(self) -> Phy {
        Phy { tries: 1, ..self }
    }

    pub fn read<B: Bus>(&self, bus: &mut B, register: u32) -> Result<u16, PhyError> {
        with_sync_tries(bus, self.mask, self.tries, |bus| e1000::pch::mdic_transaction(bus, ADDRESS, register, None)).map_err(PhyError::Busy)?.ok_or(PhyError::Mdi)
    }

    pub fn write<B: Bus>(&self, bus: &mut B, register: u32, value: u16) -> Result<(), PhyError> {
        with_sync_tries(bus, self.mask, self.tries, |bus| e1000::pch::mdic_transaction(bus, ADDRESS, register, Some(value))).map_err(PhyError::Busy)?.ok_or(PhyError::Mdi).map(|_| ())
    }

    /// The PHY reset through the MAC (CTRL.PHY_RST for a pause), holding
    /// the semaphore - unless the firmware blocks it (MANC), which is
    /// left alone: Some(false). Then the PHY's configuration from the
    /// NVM waited for (CFG_DONE for this port in `cfg_done` - EEMNGCTL,
    /// or the I210's own at 0x12030 - 100 ms; QEMU's card never says it,
    /// and Linux goes on too).
    pub fn reset<B: Bus>(&self, bus: &mut B, function: u8, cfg_done: usize) -> Result<bool, PhyError> {
        if bus.read(reg::MANC) & reg::MANC_BLK_PHY_RST_ON_IDE != 0 {
            return Ok(false);
        }
        with_sync(bus, self.mask, |bus| {
            let control = bus.read(reg::CTRL);
            bus.write(reg::CTRL, control | reg::CTRL_PHY_RST);
            let _ = bus.read(reg::STATUS);
            bus.pause();
            bus.write(reg::CTRL, control & !reg::CTRL_PHY_RST);
            let _ = bus.read(reg::STATUS);
        })
        .map_err(PhyError::Busy)?;
        let done = reg::EEMNGCTL_CFG_DONE_PORT_0 << function;
        let deadline = bus.ticks() + 10;
        while bus.read(cfg_done) & done == 0 && bus.ticks() < deadline {
            bus.pause();
        }
        Ok(true)
    }

    /// Autonegotiation started: every 10/100 mode and 1000 full
    /// advertised, no pause; BMCR's enable and restart set, power-down
    /// and isolate cleared (a PHY powered down at a driver's shutdown
    /// comes back). Not waited for.
    pub fn start_autoneg<B: Bus>(&self, bus: &mut B) -> Result<(), PhyError> {
        let status = self.read(bus, mii::MII_BMSR)?;
        if status & mii::BMSR_ANEGCAPABLE == 0 {
            return Err(PhyError::Mdi);
        }
        let advertise = self.read(bus, mii::MII_ADVERTISE)?;
        let keep = !(mii::ADVERTISE_10HALF | mii::ADVERTISE_10FULL | mii::ADVERTISE_100HALF | mii::ADVERTISE_100FULL | mii::ADVERTISE_PAUSE_CAP | mii::ADVERTISE_PAUSE_ASYM);
        self.write(bus, mii::MII_ADVERTISE, (advertise & keep) | mii::ADVERTISED)?;
        let gigabit = self.read(bus, mii::MII_CTRL1000)?;
        self.write(bus, mii::MII_CTRL1000, (gigabit & !mii::ADVERTISE_1000HALF) | mii::ADVERTISE_1000FULL)?;
        let control = self.read(bus, mii::MII_BMCR)?;
        self.write(bus, mii::MII_BMCR, (control & !(mii::BMCR_PDOWN | mii::BMCR_ISOLATE)) | mii::BMCR_ANENABLE | mii::BMCR_ANRESTART)
    }

    /// The registers `Negotiation::read` needs. BMSR twice: its link bit
    /// latches low, so the second read says now.
    /// All seven reads under one hold of the semaphore: a quick look
    /// takes it once and gives it back once.
    pub fn registers<B: Bus>(&self, bus: &mut B) -> Result<Registers, PhyError> {
        let read = |bus: &mut B, register| e1000::pch::mdic_transaction(bus, ADDRESS, register, None);
        with_sync_tries(bus, self.mask, self.tries, |bus| {
            let control = read(bus, mii::MII_BMCR)?;
            let _ = read(bus, mii::MII_BMSR)?;
            Some(Registers {
                control,
                status: read(bus, mii::MII_BMSR)?,
                advertise: read(bus, mii::MII_ADVERTISE)?,
                partner: read(bus, mii::MII_LPA)?,
                gigabit: read(bus, mii::MII_CTRL1000)?,
                gigabit_partner: read(bus, mii::MII_STAT1000)?,
            })
        })
        .map_err(PhyError::Busy)?
        .ok_or(PhyError::Mdi)
    }
}

/// The MII registers autonegotiation's state is read from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub control: u16,
    pub status: u16,
    pub advertise: u16,
    pub partner: u16,
    pub gigabit: u16,
    pub gigabit_partner: u16,
}

/// Where autonegotiation stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Negotiation {
    /// Not enabled (BMCR): the speed is forced.
    Disabled,
    /// The partner says something is wrong (remote fault).
    Fault,
    /// Not complete yet.
    Negotiating,
    /// Complete, and no mode both sides advertise.
    NoCommonMode,
    /// Complete: the best mode both advertise (802.3 annex 28B's order).
    Resolved { speed: u16, full: bool },
}

impl Negotiation {
    pub fn read(r: Registers) -> Negotiation {
        if r.control & mii::BMCR_ANENABLE == 0 {
            return Negotiation::Disabled;
        }
        if r.status & mii::BMSR_RFAULT != 0 {
            return Negotiation::Fault;
        }
        if r.status & mii::BMSR_ANEGCOMPLETE == 0 {
            return Negotiation::Negotiating;
        }
        let common = r.advertise & r.partner;
        let order: [(bool, u16, bool); 6] = [
            (r.gigabit & mii::ADVERTISE_1000FULL != 0 && r.gigabit_partner & mii::LPA_1000FULL != 0, 1000, true),
            (r.gigabit & mii::ADVERTISE_1000HALF != 0 && r.gigabit_partner & mii::LPA_1000HALF != 0, 1000, false),
            (common & mii::ADVERTISE_100FULL != 0, 100, true),
            (common & mii::ADVERTISE_100HALF != 0, 100, false),
            (common & mii::ADVERTISE_10FULL != 0, 10, true),
            (common & mii::ADVERTISE_10HALF != 0, 10, false),
        ];
        match order.iter().find(|(both, _, _)| *both) {
            Some(&(_, speed, full)) => Negotiation::Resolved { speed, full },
            None => Negotiation::NoCommonMode,
        }
    }

    /// The link bit of the same reading.
    pub fn link(r: Registers) -> bool {
        r.status & mii::BMSR_LSTATUS != 0
    }
}

impl core::fmt::Display for Negotiation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Negotiation::Disabled => write!(f, "autonegotiation off"),
            Negotiation::Fault => write!(f, "the partner reports a fault"),
            Negotiation::Negotiating => write!(f, "still negotiating"),
            Negotiation::NoCommonMode => write!(f, "no mode in common with the partner"),
            Negotiation::Resolved { speed, full } => write!(f, "negotiated {speed} Mb/s {} duplex", if *full { "full" } else { "half" }),
        }
    }
}
