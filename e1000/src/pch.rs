//! Intel's I219, the Ethernet of PCs since 2015 (K5): an e1000 whose MAC
//! is in the chipset (the PCH) and whose PHY is a chip of its own beside
//! it. Its rings and descriptors are e1000's legacy ones - `Card` drives
//! them - but before them comes what Linux's e1000e does for the PCH
//! families: this module.
//!
//! Every step here follows Linux v6.12, `drivers/net/ethernet/intel/
//! e1000e/` (`ich8lan.c`, `ich8lan.h`, `hw.h`, `netdev.c`); each function
//! names the one it follows. Nothing here has run on hardware: QEMU has
//! no I219, so it is tested against `tests`' simulated PCH only.
//!
//! This step (i219-1, step 1): which I219 a device is, the semaphore
//! shared with the Management Engine, and the NVM - read only, from the
//! flash through the MAC's registers, its checksum checked. Nothing is
//! ever written to the NVM: Linux "fixes" an OEM image's checksum bit on
//! the older PCHs (`e1000_validate_nvm_checksum_ich8lan`); this driver
//! refuses such a card instead.

use crate::{desc, layout, reg as legacy, Bus, Card, Dma, RX_DESCRIPTORS, TX_DESCRIPTORS, BUFFER};
use core::sync::atomic::{fence, Ordering};

/// The PCH families, as Linux's `board_pch_*` (netdev.c's table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pch {
    /// Sunrise Point (Skylake, Kaby Lake), Lewisburg; some Comet Lake.
    Spt,
    /// Cannon Point, Ice Lake, Comet Lake.
    Cnp,
    /// Tiger Lake.
    Tgp,
    /// Alder Lake, Raptor Lake.
    Adp,
    /// Meteor Lake, and Linux's later ones on its MTP board (Lunar Lake,
    /// Arrow Lake, Panther Lake, Nova Lake).
    Mtp,
}

/// Every I219 Linux v6.12 knows: (PCI device number, model, family).
/// Made from `hw.h`'s E1000_DEV_ID_PCH_*_I219_* numbers and `netdev.c`'s
/// `e1000_pci_tbl` boards by a script, not typed: the comment on each is
/// its name in `hw.h`.
pub const I219: [(u16, &str, Pch); 55] = [
    (0x156f, "I219-LM", Pch::Spt), // PCH_SPT_I219_LM
    (0x1570, "I219-V", Pch::Spt), // PCH_SPT_I219_V
    (0x15b7, "I219-LM", Pch::Spt), // PCH_SPT_I219_LM2
    (0x15b8, "I219-V", Pch::Spt), // PCH_SPT_I219_V2
    (0x15b9, "I219-LM", Pch::Spt), // PCH_LBG_I219_LM3
    (0x15d7, "I219-LM", Pch::Spt), // PCH_SPT_I219_LM4
    (0x15d8, "I219-V", Pch::Spt), // PCH_SPT_I219_V4
    (0x15e3, "I219-LM", Pch::Spt), // PCH_SPT_I219_LM5
    (0x15d6, "I219-V", Pch::Spt), // PCH_SPT_I219_V5
    (0x15bd, "I219-LM", Pch::Cnp), // PCH_CNP_I219_LM6
    (0x15be, "I219-V", Pch::Cnp), // PCH_CNP_I219_V6
    (0x15bb, "I219-LM", Pch::Cnp), // PCH_CNP_I219_LM7
    (0x15bc, "I219-V", Pch::Cnp), // PCH_CNP_I219_V7
    (0x15df, "I219-LM", Pch::Cnp), // PCH_ICP_I219_LM8
    (0x15e0, "I219-V", Pch::Cnp), // PCH_ICP_I219_V8
    (0x15e1, "I219-LM", Pch::Cnp), // PCH_ICP_I219_LM9
    (0x15e2, "I219-V", Pch::Cnp), // PCH_ICP_I219_V9
    (0x0d4e, "I219-LM", Pch::Cnp), // PCH_CMP_I219_LM10
    (0x0d4f, "I219-V", Pch::Cnp), // PCH_CMP_I219_V10
    (0x0d4c, "I219-LM", Pch::Cnp), // PCH_CMP_I219_LM11
    (0x0d4d, "I219-V", Pch::Cnp), // PCH_CMP_I219_V11
    (0x0d53, "I219-LM", Pch::Spt), // PCH_CMP_I219_LM12
    (0x0d55, "I219-V", Pch::Spt), // PCH_CMP_I219_V12
    (0x15fb, "I219-LM", Pch::Tgp), // PCH_TGP_I219_LM13
    (0x15fc, "I219-V", Pch::Tgp), // PCH_TGP_I219_V13
    (0x15f9, "I219-LM", Pch::Tgp), // PCH_TGP_I219_LM14
    (0x15fa, "I219-V", Pch::Tgp), // PCH_TGP_I219_V14
    (0x15f4, "I219-LM", Pch::Tgp), // PCH_TGP_I219_LM15
    (0x15f5, "I219-V", Pch::Tgp), // PCH_TGP_I219_V15
    (0x0dc5, "I219-LM", Pch::Adp), // PCH_RPL_I219_LM23
    (0x0dc6, "I219-V", Pch::Adp), // PCH_RPL_I219_V23
    (0x1a1e, "I219-LM", Pch::Adp), // PCH_ADP_I219_LM16
    (0x1a1f, "I219-V", Pch::Adp), // PCH_ADP_I219_V16
    (0x1a1c, "I219-LM", Pch::Adp), // PCH_ADP_I219_LM17
    (0x1a1d, "I219-V", Pch::Adp), // PCH_ADP_I219_V17
    (0x0dc7, "I219-LM", Pch::Adp), // PCH_RPL_I219_LM22
    (0x0dc8, "I219-V", Pch::Adp), // PCH_RPL_I219_V22
    (0x550c, "I219-LM", Pch::Adp), // PCH_ADP_I219_LM19
    (0x550d, "I219-V", Pch::Adp), // PCH_ADP_I219_V19
    (0x550a, "I219-LM", Pch::Mtp), // PCH_MTP_I219_LM18
    (0x550b, "I219-V", Pch::Mtp), // PCH_MTP_I219_V18
    (0x550e, "I219-LM", Pch::Mtp), // PCH_LNP_I219_LM20
    (0x550f, "I219-V", Pch::Mtp), // PCH_LNP_I219_V20
    (0x5510, "I219-LM", Pch::Mtp), // PCH_LNP_I219_LM21
    (0x5511, "I219-V", Pch::Mtp), // PCH_LNP_I219_V21
    (0x57a0, "I219-LM", Pch::Mtp), // PCH_ARL_I219_LM24
    (0x57a1, "I219-V", Pch::Mtp), // PCH_ARL_I219_V24
    (0x57b3, "I219-LM", Pch::Mtp), // PCH_PTP_I219_LM25
    (0x57b4, "I219-V", Pch::Mtp), // PCH_PTP_I219_V25
    (0x57b5, "I219-LM", Pch::Mtp), // PCH_PTP_I219_LM26
    (0x57b6, "I219-V", Pch::Mtp), // PCH_PTP_I219_V26
    (0x57b7, "I219-LM", Pch::Mtp), // PCH_PTP_I219_LM27
    (0x57b8, "I219-V", Pch::Mtp), // PCH_PTP_I219_V27
    (0x57b9, "I219-LM", Pch::Mtp), // PCH_NVL_I219_LM29
    (0x57ba, "I219-V", Pch::Mtp), // PCH_NVL_I219_V29
];

/// The I219 with this PCI number, if it is one: its model and family.
pub fn i219(vendor: u16, device: u16) -> Option<(&'static str, Pch)> {
    I219.iter().find(|&&(id, _, _)| vendor == crate::VENDOR && id == device).map(|&(_, model, pch)| (model, pch))
}

/// The registers this module uses: offsets into BAR 0 (Linux's `regs.h`,
/// `ich8lan.h`, `defines.h`).
pub mod reg {
    /// Extended configuration control: SWFLAG is the software half of
    /// the semaphore shared with the Management Engine's firmware.
    pub const EXTCNF_CTRL: usize = 0x00F00;
    pub const EXTCNF_CTRL_SWFLAG: u32 = 0x20;
    /// The firmware's semaphore and mode: only said, when the flag is
    /// not given up.
    pub const FWSM: usize = 0x05B54;
    /// The straps: the NVM's size (bits 5:1, in 4 KiB less one).
    pub const STRAP: usize = 0x0000C;
    /// From the SPT on the GbE flash region is reached through these,
    /// in the MAC's own registers (E1000_FLASH_BASE_ADDR), 32 bits wide
    /// only: HSFSTS in the low half of its word, HSFCTL in the high.
    pub const FLASH: usize = 0xE000;
    pub const HSFSTS: usize = FLASH + 0x0004;
    pub const FADDR: usize = FLASH + 0x0008;
    pub const FDATA0: usize = FLASH + 0x0010;
    /// HSFSTS: cycle done, cycle error, direct access error (the three
    /// written as 1 to clear), cycle in progress, descriptor valid.
    pub const FLCDONE: u32 = 1 << 0;
    pub const FLCERR: u32 = 1 << 1;
    pub const DAEL: u32 = 1 << 2;
    pub const FLCINPROG: u32 = 1 << 5;
    pub const FLDESVALID: u32 = 1 << 14;
    /// HSFCTL: go, the cycle (bits 2:1, read is 0) and the byte count
    /// less one (bits 9:8).
    pub const FLCGO: u32 = 1 << 0;
    pub const FLCYCLE_MASK: u32 = 3 << 1;
    pub const FLDBCOUNT_MASK: u32 = 3 << 8;
    pub const FLDBCOUNT_DWORD: u32 = 3 << 8;
}

/// The NVM words this driver reads: the first 64, those the checksum
/// covers (NVM_CHECKSUM_REG is the last of them).
pub const NVM_WORDS: usize = 0x40;
/// What they add up to in a good image (NVM_SUM).
pub const NVM_SUM: u16 = 0xBABA;
/// The word whose bit 0 says the image's checksum was made (NVM_COMPAT,
/// NVM_COMPAT_VALID_CSUM): clear in an OEM's image that never had one.
pub const NVM_COMPAT: usize = 0x03;
pub const NVM_COMPAT_VALID_CSUM: u16 = 0x0001;
/// The word whose high byte says whether a bank is valid
/// (E1000_ICH_NVM_SIG_WORD), and how (..._VALID_SIG_MASK, ..._SIG_VALUE).
const NVM_SIG_WORD: u32 = 0x13;
const NVM_VALID_SIG_MASK: u32 = 0xC0;
const NVM_SIG_VALUE: u32 = 0x80;
/// How often a flash cycle that failed is tried again
/// (ICH_FLASH_CYCLE_REPEAT_COUNT: once, and this many more).
const FLASH_REPEAT: u32 = 10;

/// How long the semaphore is waited for, in ticks (100 a second): the
/// software flag to be free (PHY_CFG_TIMEOUT, 100 ms), then to stick
/// once set (SW_FLAG_TIMEOUT, 1 s).
pub const FLAG_FREE_WAIT: u64 = 10;
pub const FLAG_TAKEN_WAIT: u64 = 100;
/// How long a flash cycle may take, in ticks. Linux waits up to 10 s
/// (ICH_FLASH_READ_COMMAND_TIMEOUT microseconds); a read of four bytes
/// takes microseconds, so 1 s is ample, and a start never hangs 10.
pub const FLASH_WAIT: u64 = 100;

/// Why an I219 is not driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The software flag stayed set, or never stuck: the Management
    /// Engine (or a driver before) holds the PHY. FWSM as read then.
    /// Not forced: taking it from the ME can wedge it, and its remote
    /// management with it.
    Semaphore { fwsm: u32 },
    /// The flash descriptor is not valid: the NVM cannot be read the
    /// way Linux reads it.
    FlashDescriptor,
    /// A flash cycle was still running after FLASH_WAIT.
    FlashBusy,
    /// A flash read failed, FLASH_REPEAT + 1 times.
    FlashError,
    /// Neither bank of the NVM says it is valid. (Linux reads bank 0
    /// then; its checksum would decide. Refused here at once.)
    NoValidBank,
    /// The first 64 words do not add up to NVM_SUM: what they add up to.
    Checksum(u16),
    /// As Checksum, in an image whose NVM_COMPAT says its checksum was
    /// never made (an OEM's): what Linux, before the TGP, "fixes" by
    /// writing the bit and a new checksum into the NVM. Never written
    /// here: refused, and reported.
    ChecksumNeverMade(u16),
    /// The ME blocks the PHY's reset, where Linux needs one to reach it
    /// ("Required LANPHYPC toggle blocked by ME", "ME blocked access to
    /// PHY after reset").
    PhyBlocked,
    /// The PHY does not answer, after SMBus forced and LANPHYPC toggled.
    PhyUnreachable,
    /// The ME did not finish undoing ULP in 2.5 s (only noted: Linux
    /// warns and goes on).
    Ulp,
    /// The NVM's PHY configuration names a page this driver cannot reach.
    PhyPage(u32),
    /// RAR 0, loaded from the NVM by the reset, is not a valid address
    /// (all zeros, or a group address): what it holds. Linux refuses
    /// the card too ("Invalid MAC Address"); none is invented here.
    Address([u8; 6]),
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match *self {
            Refusal::Semaphore { fwsm } => write!(f, "the Management Engine did not give up the PHY's semaphore (FWSM {fwsm:#010x}) - not forced, not driven"),
            Refusal::FlashDescriptor => write!(f, "the flash descriptor is not valid: its NVM cannot be read - not driven"),
            Refusal::FlashBusy => write!(f, "the flash stayed busy - not driven"),
            Refusal::FlashError => write!(f, "reading its NVM from the flash failed - not driven"),
            Refusal::NoValidBank => write!(f, "NVM rule \"no bank\": neither bank's signature word (0x13) says valid - not driven"),
            Refusal::Checksum(sum) => write!(f, "NVM rule \"checksum\": words 0-0x3f add up to {sum:#06x}, not {NVM_SUM:#06x} - not driven, the NVM left as it is"),
            Refusal::PhyBlocked => write!(f, "the Management Engine blocks the PHY's reset - not forced, not driven"),
            Refusal::PhyUnreachable => write!(f, "its PHY does not answer, after SMBus mode and a LANPHYPC power cycle - not driven"),
            Refusal::Ulp => write!(f, "the Management Engine did not take the PHY out of ULP in 2.5 s"),
            Refusal::Address(a) => write!(f, "its address from the NVM, {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, is not a valid one (zero, or a group address) - not driven, none invented", a[0], a[1], a[2], a[3], a[4], a[5]),
            Refusal::PhyPage(page) => write!(f, "its NVM configures PHY page {page}, which this driver cannot reach - not driven"),
            Refusal::ChecksumNeverMade(sum) => write!(f, "NVM rule \"valid bit\": NVM_COMPAT says the checksum was never made, and words 0-0x3f add up to {sum:#06x}, not {NVM_SUM:#06x}; Linux would write the NVM to fix that, this driver never does - not driven, please report it"),
        }
    }
}

/// Waits until `done` says so, or `ticks` have gone: whether it did.
fn wait<B: Bus>(bus: &mut B, ticks: u64, mut done: impl FnMut(&mut B) -> bool) -> bool {
    let deadline = bus.ticks() + ticks;
    loop {
        if done(bus) {
            return true;
        }
        if bus.ticks() >= deadline {
            return false;
        }
        bus.pause();
    }
}

/// The semaphore shared with the Management Engine, held: given back
/// when dropped - on every path, an early return or an error included.
pub struct SwFlag<'a, B: Bus> {
    bus: &'a mut B,
}

impl<B: Bus> SwFlag<'_, B> {
    /// The card, while the flag is held.
    pub fn bus(&mut self) -> &mut B {
        self.bus
    }

    /// Let go of without writing: only after a global reset, which
    /// clears the flag itself (Linux's `e1000_reset_hw_ich8lan` clears
    /// only its own note of it then, and writes nothing).
    fn reset_cleared(self) {
        core::mem::forget(self);
    }
}

/// Takes the software flag (Linux's `e1000_acquire_swflag_ich8lan`):
/// waits for it to be free, sets it, and waits for it to stick - the
/// firmware holding its own half keeps it from sticking. Each wait is
/// bounded; at the end of the second the flag is cleared again before
/// the refusal.
pub fn acquire<B: Bus>(bus: &mut B) -> Result<SwFlag<'_, B>, Refusal> {
    let mut extcnf = 0;
    if !wait(bus, FLAG_FREE_WAIT, |bus| {
        extcnf = bus.read(reg::EXTCNF_CTRL);
        extcnf & reg::EXTCNF_CTRL_SWFLAG == 0
    }) {
        // "SW has already locked the resource": not ours to clear.
        return Err(Refusal::Semaphore { fwsm: bus.read(reg::FWSM) });
    }
    bus.write(reg::EXTCNF_CTRL, extcnf | reg::EXTCNF_CTRL_SWFLAG);
    if !wait(bus, FLAG_TAKEN_WAIT, |bus| bus.read(reg::EXTCNF_CTRL) & reg::EXTCNF_CTRL_SWFLAG != 0) {
        // "FW or HW has it": our half taken back, as Linux does.
        let fwsm = bus.read(reg::FWSM);
        let extcnf = bus.read(reg::EXTCNF_CTRL);
        bus.write(reg::EXTCNF_CTRL, extcnf & !reg::EXTCNF_CTRL_SWFLAG);
        return Err(Refusal::Semaphore { fwsm });
    }
    Ok(SwFlag { bus })
}

/// Linux's `e1000_release_swflag_ich8lan`: cleared if it is still set.
impl<B: Bus> Drop for SwFlag<'_, B> {
    fn drop(&mut self) {
        let extcnf = self.bus.read(reg::EXTCNF_CTRL);
        if extcnf & reg::EXTCNF_CTRL_SWFLAG != 0 {
            self.bus.write(reg::EXTCNF_CTRL, extcnf & !reg::EXTCNF_CTRL_SWFLAG);
        }
    }
}

/// HSFSTS, the low half of its word.
fn flash_status<B: Bus>(bus: &mut B) -> u32 {
    bus.read(reg::HSFSTS) & 0xFFFF
}

/// Linux's `e1000_flash_cycle_init_ich8lan`, the SPT's way (32-bit
/// writes, HSFCTL's half left 0): the errors cleared, and the cycle-done
/// bit set once no cycle is running.
fn flash_cycle_init<B: Bus>(bus: &mut B) -> Result<(), Refusal> {
    let mut status = flash_status(bus);
    if status & reg::FLDESVALID == 0 {
        return Err(Refusal::FlashDescriptor);
    }
    status |= reg::FLCERR | reg::DAEL;
    bus.write(reg::HSFSTS, status & 0xFFFF);
    if status & reg::FLCINPROG != 0 {
        if !wait(bus, FLASH_WAIT, |bus| {
            status = flash_status(bus);
            status & reg::FLCINPROG == 0
        }) {
            return Err(Refusal::FlashBusy);
        }
    }
    status |= reg::FLCDONE;
    bus.write(reg::HSFSTS, status & 0xFFFF);
    Ok(())
}

/// Linux's `e1000_flash_cycle_ich8lan`: go, then wait for done. Whether
/// it ended without an error.
fn flash_cycle<B: Bus>(bus: &mut B) -> bool {
    let control = (bus.read(reg::HSFSTS) >> 16) | reg::FLCGO;
    bus.write(reg::HSFSTS, control << 16);
    let mut status = 0;
    wait(bus, FLASH_WAIT, |bus| {
        status = flash_status(bus);
        status & reg::FLCDONE != 0
    });
    status & reg::FLCDONE != 0 && status & reg::FLCERR == 0
}

/// Linux's `e1000_read_flash_dword_ich8lan` and `..._data32_ich8lan`:
/// the dword at word `offset` of the flash region. A read cycle only -
/// this module has no other.
pub fn read_flash_dword<B: Bus>(bus: &mut B, offset: u32) -> Result<u32, Refusal> {
    // Words to bytes; the region's base is 0 from the SPT on.
    let address = (offset << 1) & 0x00FF_FFFF;
    let mut tries = 0;
    loop {
        flash_cycle_init(bus)?;
        let control = ((bus.read(reg::HSFSTS) >> 16) & !(reg::FLDBCOUNT_MASK | reg::FLCYCLE_MASK)) | reg::FLDBCOUNT_DWORD;
        bus.write(reg::HSFSTS, control << 16);
        bus.write(reg::FADDR, address);
        if flash_cycle(bus) {
            return Ok(bus.read(reg::FDATA0));
        }
        // An error: tried again, a few times. Never done: given up.
        let status = flash_status(bus);
        if status & reg::FLCERR == 0 && status & reg::FLCDONE == 0 {
            return Err(Refusal::FlashBusy);
        }
        tries += 1;
        if tries > FLASH_REPEAT {
            return Err(Refusal::FlashError);
        }
    }
}

/// A bank's size, in words, from the straps (`e1000_init_nvm_params_
/// ich8lan`, the SPT's way): the NVM is two banks.
pub fn bank_words<B: Bus>(bus: &mut B) -> u32 {
    let bytes = (((bus.read(reg::STRAP) >> 1) & 0x1F) + 1) * 4096;
    bytes / 2 / 2
}

/// Linux's `e1000_valid_nvm_bank_detect_ich8lan`, the SPT's way: the
/// bank whose signature word says valid, 0 before 1.
pub fn valid_bank<B: Bus>(bus: &mut B, bank_words: u32) -> Result<u32, Refusal> {
    for bank in 0..2 {
        let dword = read_flash_dword(bus, NVM_SIG_WORD + bank * bank_words)?;
        if ((dword >> 8) & 0xFF) & NVM_VALID_SIG_MASK == NVM_SIG_VALUE {
            return Ok(bank);
        }
    }
    Err(Refusal::NoValidBank)
}

/// The NVM's first NVM_WORDS words, from its valid bank, two at a time
/// (`e1000_read_nvm_spt`), their checksum checked
/// (`e1000e_validate_nvm_checksum_generic`). Read only: a bad checksum
/// refuses the card, and nothing is written back.
pub fn read_nvm<B: Bus>(bus: &mut B) -> Result<[u16; NVM_WORDS], Refusal> {
    let size = bank_words(bus);
    let base = valid_bank(bus, size)? * size;
    let mut words = [0u16; NVM_WORDS];
    for i in (0..NVM_WORDS).step_by(2) {
        let dword = read_flash_dword(bus, base + i as u32)?;
        words[i] = dword as u16;
        words[i + 1] = (dword >> 16) as u16;
    }
    let sum = words.iter().fold(0u16, |sum, &word| sum.wrapping_add(word));
    if sum != NVM_SUM {
        // Which rule: Linux's `e1000_validate_nvm_checksum_ich8lan` looks
        // at the valid bit first; here it only names the refusal.
        return Err(if words[NVM_COMPAT] & NVM_COMPAT_VALID_CSUM == 0 { Refusal::ChecksumNeverMade(sum) } else { Refusal::Checksum(sum) });
    }
    Ok(words)
}

/// The PHY's registers, reached through the MAC's MDIC register (Linux's
/// `phy.c`, `ich8lan.c`; step 2's first part).
pub mod mdi {
    /// MDI control: data (15:0), register (20:16), PHY address (25:21),
    /// write or read (26, 27), ready (28), error (30).
    pub const MDIC: usize = 0x00020;
    pub const REG_SHIFT: u32 = 16;
    pub const REG_MASK: u32 = 0x001F_0000;
    pub const PHY_SHIFT: u32 = 21;
    pub const OP_WRITE: u32 = 0x0400_0000;
    pub const OP_READ: u32 = 0x0800_0000;
    pub const READY: u32 = 0x1000_0000;
    pub const ERROR: u32 = 0x4000_0000;
    /// The five bits a register number has on the bus; above 15 a
    /// register is on the page last selected (MAX_PHY_MULTI_PAGE_REG).
    pub const MAX_REG: u32 = 0x1F;
    pub const MAX_MULTI_PAGE_REG: u32 = 0xF;
    /// The page select register, written with page << 5 (IGP's), on
    /// PHY address 1.
    pub const PAGE_SELECT: u32 = 0x1F;
    pub const PAGE_SHIFT: u32 = 5;
    /// Pages from here on are the PHY's own (HV_INTC_FC_PAGE_START), on
    /// address 1; page 0's registers are on address 2. Pages between,
    /// and page 800 (the wake-up registers, BM_WUC_PAGE), need ways of
    /// their own that this driver does not use: refused.
    pub const FC_PAGE_START: u32 = 768;
    pub const WUC_PAGE: u32 = 800;

    /// Linux's PHY_REG(page, reg).
    pub const fn reg(page: u32, reg: u32) -> u32 {
        (page << PAGE_SHIFT) | (reg & MAX_REG)
    }
    /// BM_PHY_REG_PAGE and BM_PHY_REG_NUM.
    pub const fn page_of(offset: u32) -> u32 {
        (offset >> PAGE_SHIFT) & 0xFFFF
    }
    pub const fn number_of(offset: u32) -> u32 {
        (offset & MAX_REG) | ((offset >> (21 - PAGE_SHIFT)) & !MAX_REG)
    }
}

/// How long one MDI transaction may take, in ticks: Linux polls
/// E1000_GEN_POLL_TIMEOUT * 3 times 50 us, about 96 ms.
pub const MDI_WAIT: u64 = 10;

/// One MDI transaction on the MAC's MDIC register, as Linux's
/// `e1000e_read_phy_reg_mdic` and `..._write_phy_reg_mdic` do it: the
/// operation written, then MDIC read until READY for at most MDI_WAIT.
/// Some(data) (a read's; a write's is not) if it ended without ERROR and
/// answered for the register asked; None otherwise. `register` is masked
/// to its five bits, `addr` to its five. The same register, bits and
/// wait on igb's cards (igb-1), whose PHY code uses it too.
pub fn mdic_transaction<B: Bus>(bus: &mut B, addr: u32, register: u32, write: Option<u16>) -> Option<u16> {
    let register = register & mdi::MAX_REG;
    let op = match write {
        Some(data) => u32::from(data) | mdi::OP_WRITE,
        None => mdi::OP_READ,
    };
    bus.write(mdi::MDIC, op | (register << mdi::REG_SHIFT) | ((addr & 0x1F) << mdi::PHY_SHIFT));
    let mut mdic = 0;
    wait(bus, MDI_WAIT, |bus| {
        mdic = bus.read(mdi::MDIC);
        mdic & mdi::READY != 0
    });
    let good = mdic & mdi::READY != 0 && mdic & mdi::ERROR == 0 && (mdic & mdi::REG_MASK) >> mdi::REG_SHIFT == register;
    good.then_some(mdic as u16)
}

/// Why the PHY could not be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhyError {
    /// The transaction did not end, ended with an error, or answered for
    /// another register - on every try.
    Mdi,
    /// A page this driver has no way to reach (1-767, or 800).
    Page(u32),
}

/// The PHY's register access, as Linux keeps it in `hw->phy`: its
/// address, and whether failed transactions are tried again.
pub struct Phy {
    pub addr: u32,
    /// `phy->retry_count`: 2 on the MTP, else 0 (`e1000_init_phy_params_
    /// pchlan`).
    pub retry_count: u32,
    /// `e1000e_enable_phy_retry`, `..._disable_phy_retry`.
    pub retry_enabled: bool,
}

impl Phy {
    pub fn new(pch: Pch) -> Phy {
        let mtp = pch == Pch::Mtp;
        Phy { addr: 1, retry_count: if mtp { 2 } else { 0 }, retry_enabled: mtp }
    }

    /// Linux's `e1000e_read_phy_reg_mdic` and `..._write_phy_reg_mdic`:
    /// one transaction, on the address set, tried again if retries are
    /// on. The register's number must fit five bits.
    fn mdic<B: Bus>(&mut self, bus: &mut B, register: u32, write: Option<u16>) -> Result<u16, PhyError> {
        let register = register & mdi::MAX_REG;
        let retries = if self.retry_enabled { self.retry_count } else { 0 };
        for attempt in 0..=retries {
            if let Some(data) = mdic_transaction(bus, self.addr, register, write) {
                return Ok(data);
            }
            if attempt != retries {
                // mdelay(10) between tries.
                bus.pause();
            }
        }
        Err(PhyError::Mdi)
    }

    /// The PHY address of a page (`e1000_get_phy_addr_for_hv_page`).
    fn addr_for(page: u32) -> u32 {
        if page >= mdi::FC_PAGE_START {
            1
        } else {
            2
        }
    }

    /// Linux's `__e1000_read_phy_reg_hv` and `__e1000_write_phy_reg_hv`,
    /// locked (the caller holds the flag) and the page not yet set: the
    /// page selected first if the register is above 15. The 82578's
    /// IEEE power-down workaround is not here: that PHY is the PCH's
    /// first (2009), never beside an I219.
    fn hv<B: Bus>(&mut self, flag: &mut SwFlag<'_, B>, offset: u32, write: Option<u16>) -> Result<u16, PhyError> {
        let mut page = mdi::page_of(offset);
        let register = mdi::number_of(offset);
        let addr = Self::addr_for(page);
        self.addr = addr;
        if page == mdi::WUC_PAGE || (page > 0 && page < mdi::FC_PAGE_START) {
            return Err(PhyError::Page(page));
        }
        if page == mdi::FC_PAGE_START {
            page = 0;
        }
        if register > mdi::MAX_MULTI_PAGE_REG {
            // e1000_set_page_igp: on address 1, then back.
            self.addr = 1;
            let selected = self.mdic(flag.bus(), mdi::PAGE_SELECT, Some((page << mdi::PAGE_SHIFT) as u16));
            self.addr = addr;
            selected?;
        }
        self.mdic(flag.bus(), mdi::MAX_REG & register, write)
    }

    /// `e1000_read_phy_reg_hv_locked`.
    pub fn read<B: Bus>(&mut self, flag: &mut SwFlag<'_, B>, offset: u32) -> Result<u16, PhyError> {
        self.hv(flag, offset, None)
    }

    /// `e1000_write_phy_reg_hv_locked`.
    pub fn write<B: Bus>(&mut self, flag: &mut SwFlag<'_, B>, offset: u32, data: u16) -> Result<(), PhyError> {
        self.hv(flag, offset, Some(data)).map(|_| ())
    }
}

/// The MAC's registers step 2 uses besides those above (Linux's
/// `regs.h`, `defines.h`, `ich8lan.h`).
pub mod mac {
    pub const CTRL: usize = 0x00000;
    pub const CTRL_LANPHYPC_OVERRIDE: u32 = 1 << 16;
    pub const CTRL_LANPHYPC_VALUE: u32 = 1 << 17;
    pub const CTRL_PHY_RST: u32 = 1 << 31;
    pub const STATUS: usize = 0x00008;
    pub const STATUS_LAN_INIT_DONE: u32 = 0x0200;
    pub const STATUS_PHYRA: u32 = 0x0400;
    pub const CTRL_EXT: usize = 0x00018;
    pub const CTRL_EXT_LPCD: u32 = 0x0004;
    pub const CTRL_EXT_FORCE_SMBUS: u32 = 0x0800;
    pub const FEXTNVM: usize = 0x00028;
    pub const FEXTNVM_SW_CONFIG_ICH8M: u32 = 1 << 27;
    pub const FEXTNVM3: usize = 0x0003C;
    pub const FEXTNVM3_PHY_CFG_COUNTER_MASK: u32 = 0x0C00_0000;
    pub const FEXTNVM3_PHY_CFG_COUNTER_50MSEC: u32 = 0x0800_0000;
    pub const FEXTNVM7: usize = 0x000E4;
    pub const FEXTNVM7_DISABLE_SMB_PERST: u32 = 0x0020;
    pub const LEDCTL: usize = 0x00E00;
    pub const EXTCNF_CTRL_GATE_PHY_CFG: u32 = 0x0080;
    pub const EXTCNF_CTRL_EXT_CNF_POINTER_MASK: u32 = 0x0FFF_0000;
    pub const EXTCNF_SIZE: usize = 0x00F08;
    pub const EXTCNF_SIZE_EXT_PCIE_LENGTH_MASK: u32 = 0x00FF_0000;
    pub const PHY_CTRL: usize = 0x00F10;
    pub const PHY_CTRL_D0A_LPLU: u32 = 0x0002;
    pub const PHY_CTRL_GBE_DISABLE: u32 = 0x0040;
    pub const CTRL_GIO_MASTER_DISABLE: u32 = 0x0004;
    pub const CTRL_RST: u32 = 0x0400_0000;
    pub const STATUS_GIO_MASTER_ENABLE: u32 = 0x0008_0000;
    pub const ICR: usize = 0x000C0;
    pub const IMC: usize = 0x000D8;
    pub const RCTL: usize = 0x00100;
    pub const TCTL: usize = 0x00400;
    pub const TCTL_PSP: u32 = 0x0008;
    pub const KABGTXD: usize = 0x03004;
    pub const KABGTXD_BGSQLBIAS: u32 = 0x0005_0000;
    pub const CTRL_SLU: u32 = 0x0040;
    pub const CTRL_FRCSPD: u32 = 0x0800;
    pub const CTRL_FRCDPX: u32 = 0x1000;
    pub const CTRL_MEHE: u32 = 0x0008_0000;
    pub const CTRL_EXT_RO_DIS: u32 = 0x0002_0000;
    pub const CTRL_EXT_PHYPDEN: u32 = 0x0010_0000;
    pub const FCTTV: usize = 0x00170;
    pub const PBECCSTS: usize = 0x0100C;
    pub const PBECCSTS_ECC_ENABLE: u32 = 0x0001_0000;
    pub const FCRTL: usize = 0x02160;
    pub const FCRTL_XONE: u32 = 0x8000_0000;
    pub const FCRTH: usize = 0x02168;
    pub const TXDCTL0: usize = 0x03828;
    pub const TXDCTL1: usize = 0x03928;
    pub const TXDCTL_PTHRESH: u32 = 0x0000_003F;
    pub const TXDCTL_WTHRESH: u32 = 0x003F_0000;
    pub const TXDCTL_FULL_TX_DESC_WB: u32 = 0x0101_0000;
    pub const TXDCTL_MAX_TX_DESC_PREFETCH: u32 = 0x0100_001F;
    pub const TARC0: usize = 0x03840;
    pub const TARC1: usize = 0x03940;
    pub const TCTL_MULR: u32 = 0x1000_0000;
    pub const RFCTL: usize = 0x05008;
    pub const RFCTL_NFSW_DIS: u32 = 0x0040;
    pub const RFCTL_NFSR_DIS: u32 = 0x0080;
    /// PCIe control: its no-snoop bits (PCIE_NO_SNOOP_ALL, the low six).
    pub const GCR: usize = 0x05B00;
    pub const GCR_NO_SNOOP_ALL: u32 = 0x3F;
    pub const FFLT_DBG: usize = 0x05F04;
    pub const FFLT_DBG_DONT_GATE_WAKE_DMA_CLK: u32 = 0x1000;
    pub const FCRTV_PCH: usize = 0x05F40;
    pub const VET: usize = 0x00038;
    pub const PBA: usize = 0x01000;
    pub const RXDCTL0: usize = 0x02828;
    pub const RXDCTL_THRESH_UNIT_DESC: u32 = 0x0100_0000;
    pub const WUC: usize = 0x05800;
    pub const CTRL_EXT_DRV_LOAD: u32 = 0x1000_0000;
    pub const FEXTNVM11: usize = 0x05BBC;
    pub const FEXTNVM11_DISABLE_MULR_FIX: u32 = 0x2000;
    /// PCI configuration space: the descriptor rings' hang state, and
    /// the bit that says a flush is needed.
    pub const PCICFG_DESC_RING_STATUS: u16 = 0xE4;
    pub const FLUSH_DESC_REQUIRED: u16 = 0x100;
    /// The flush descriptor's command: insert the FCS; and its length.
    pub const TXD_CMD_IFCS: u32 = 0x0200_0000;
    pub const FLUSH_LENGTH: u32 = 512;
    pub const H2ME: usize = 0x05B50;
    pub const H2ME_ULP: u32 = 0x0800;
    pub const H2ME_ENFORCE_SETTINGS: u32 = 0x1000;
    /// FWSM: the PHY may be reset (else the ME blocks it), the ME's
    /// firmware is there, its ULP configuration is not finished.
    pub const FWSM_RSPCIPHY: u32 = 0x0040;
    pub const FWSM_ULP_CFG_DONE: u32 = 0x0400;
    pub const FWSM_FW_VALID: u32 = 0x8000;
    /// STRAP's SMBus address (bits 23:17) and frequency (13:12).
    pub const STRAP_SMBUS_ADDRESS_MASK: u32 = 0x00FE_0000;
    pub const STRAP_SMBUS_ADDRESS_SHIFT: u32 = 17;
    pub const STRAP_SMT_FREQ_MASK: u32 = 0x3000;
    pub const STRAP_SMT_FREQ_SHIFT: u32 = 12;
}

/// The PHY's registers step 2 uses (Linux's `ich8lan.h`, `phy.h`).
pub mod phy_reg {
    use super::mdi::reg;
    pub const PHYSID1: u32 = 2;
    pub const PHYSID2: u32 = 3;
    pub const REVISION_MASK: u32 = 0xFFFF_FFF0;
    pub const CV_SMB_CTRL: u32 = reg(769, 23);
    pub const CV_SMB_CTRL_FORCE_SMBUS: u16 = 0x0001;
    pub const BM_PORT_GEN_CFG: u32 = reg(769, 17);
    pub const BM_WUC_HOST_WU_BIT: u16 = 1 << 4;
    pub const HV_PM_CTRL: u32 = reg(770, 17);
    pub const HV_PM_CTRL_K1_ENABLE: u16 = 0x4000;
    pub const I218_ULP_CONFIG1: u32 = reg(779, 16);
    pub const ULP_START: u16 = 0x0001;
    /// What `e1000_disable_ulp_lpt_lp` clears: IND, STICKY_ULP,
    /// RESET_TO_SMBUS, WOL_HOST, INBAND_EXIT, EN_ULP_LANPHYPC,
    /// DIS_CLR_STICKY_ON_PERST, DISABLE_SMB_PERST.
    pub const ULP_CLEARED: u16 = 0x0004 | 0x0010 | 0x0100 | 0x0040 | 0x0020 | 0x0400 | 0x0800 | 0x1000;
    pub const HV_LED_CONFIG: u32 = reg(768, 30);
    pub const HV_SMB_ADDR: u32 = reg(768, 26);
    pub const HV_SMB_ADDR_MASK: u16 = 0x007F;
    pub const HV_SMB_ADDR_PEC_EN: u16 = 0x0200;
    pub const HV_SMB_ADDR_VALID: u16 = 0x0080;
    pub const HV_SMB_ADDR_FREQ_MASK: u16 = 0x1100;
    pub const HV_SMB_ADDR_FREQ_LOW_SHIFT: u32 = 8;
    pub const HV_SMB_ADDR_FREQ_HIGH_SHIFT: u32 = 12;
    /// The MII registers (page 0): control, status, advertisement, and
    /// 1000BASE-T control.
    pub const MII_BMCR: u32 = 0;
    pub const BMCR_ANENABLE: u16 = 0x1000;
    pub const BMCR_ANRESTART: u16 = 0x0200;
    pub const MII_BMSR: u32 = 1;
    pub const BMSR_LSTATUS: u16 = 0x0004;
    pub const MII_ADVERTISE: u32 = 4;
    pub const ADVERTISE_10HALF: u16 = 0x0020;
    pub const ADVERTISE_10FULL: u16 = 0x0040;
    pub const ADVERTISE_100HALF: u16 = 0x0080;
    pub const ADVERTISE_100FULL: u16 = 0x0100;
    pub const ADVERTISE_PAUSE_CAP: u16 = 0x0400;
    pub const ADVERTISE_PAUSE_ASYM: u16 = 0x0800;
    pub const MII_CTRL1000: u32 = 9;
    pub const ADVERTISE_1000HALF: u16 = 0x0100;
    pub const ADVERTISE_1000FULL: u16 = 0x0200;
    pub const CTL1000_ENABLE_MASTER: u16 = 0x1000;
    /// The 82577-style PHY's configuration and second control register.
    pub const I82577_CFG_REG: u32 = 22;
    pub const I82577_CFG_ASSERT_CRS_ON_TX: u16 = 1 << 15;
    pub const I82577_CFG_ENABLE_DOWNSHIFT: u16 = 3 << 10;
    pub const I82577_PHY_CTRL_2: u32 = 18;
    pub const I82577_PHY_CTRL2_MDIX_CFG_MASK: u16 = 0x0600;
    pub const I82577_PHY_CTRL2_AUTO_MDI_MDIX: u16 = 0x0400;
    /// The flow control pause time, in the PHY too (on an I217-type PHY).
    pub const FC_PAUSE_TIME: u32 = reg(769, 27);
    pub const HV_OEM_BITS: u32 = reg(768, 25);
    pub const HV_OEM_BITS_LPLU: u16 = 0x0004;
    pub const HV_OEM_BITS_GBE_DIS: u16 = 0x0040;
    pub const HV_OEM_BITS_RESTART_AN: u16 = 0x0400;
}

/// Waits `ms` milliseconds, at least a pause: the Bus's pauses are
/// ticks, longer than Linux's shortest delays - the order is the same.
fn delay<B: Bus>(bus: &mut B, ms: u64) {
    for _ in 0..ms.div_ceil(10).max(1) {
        bus.pause();
    }
}

/// Linux's `e1e_flush`: a read of STATUS, so the writes before it have
/// reached the card.
fn flush<B: Bus>(bus: &mut B) {
    let _ = bus.read(mac::STATUS);
}

/// One NVM word, from the valid bank, read only (`e1000_read_nvm_spt`
/// for one word): the extended configuration region lies past the
/// checksummed 64. Up to E1000_ICH8_SHADOW_RAM_WORDS.
pub fn nvm_word<B: Bus>(bus: &mut B, offset: u32) -> Result<u16, Refusal> {
    if offset >= 2048 {
        return Err(Refusal::FlashError);
    }
    let size = bank_words(bus);
    let at = valid_bank(bus, size)? * size + offset;
    let dword = read_flash_dword(bus, at & !1)?;
    Ok(if at % 2 == 0 { dword as u16 } else { (dword >> 16) as u16 })
}

/// What the ring flush needs from the program, which owns the rings
/// and the PCI configuration space (Linux's `e1000_flush_desc_rings`).
pub trait Rings {
    /// PCI configuration word `PCICFG_DESC_RING_STATUS`.
    fn hang_state(&mut self) -> u16;
    /// Writes Linux's flush descriptor at index `at` of the transmit
    /// ring - buffer the ring's own DMA address, lower word
    /// `TXD_CMD_IFCS | FLUSH_LENGTH`, upper 0 - with a write barrier
    /// after it; returns the next index (wrapping).
    fn put_flush_descriptor(&mut self, at: u32) -> u32;
}

/// What the PHY's start found that Linux only warns about.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Notes {
    /// `e1000_disable_ulp_lpt_lp` failed ("Failed to disable ULP"): the
    /// start went on, as Linux's does.
    pub ulp_failed: bool,
    /// The ME took more than a second to finish its ULP configuration
    /// ("This is a firmware bug").
    pub ulp_slow: bool,
    /// The ME blocked the PHY's reset ("Reset blocked by ME"): not reset.
    pub reset_blocked: bool,
    /// The PHY's id (PHYSID1 << 16 | PHYSID2's top bits).
    pub phy_id: u32,
}

/// Linux's `e1000_check_reset_block_ich8lan`: whether the ME blocks the
/// PHY's reset, after up to 30 waits of 10 ms for it to allow it.
pub fn reset_blocked<B: Bus>(bus: &mut B) -> bool {
    let mut tries = 0;
    loop {
        let blocked = bus.read(reg::FWSM) & mac::FWSM_RSPCIPHY == 0;
        if !blocked {
            return false;
        }
        if tries >= 30 {
            return true;
        }
        tries += 1;
        delay(bus, 10);
    }
}

/// Linux's `e1000_gate_hw_phy_config_ich8lan`.
fn gate_phy_config<B: Bus>(bus: &mut B, gate: bool) {
    let extcnf = bus.read(reg::EXTCNF_CTRL);
    let extcnf = if gate { extcnf | mac::EXTCNF_CTRL_GATE_PHY_CFG } else { extcnf & !mac::EXTCNF_CTRL_GATE_PHY_CFG };
    bus.write(reg::EXTCNF_CTRL, extcnf);
}

/// Linux's `e1000_toggle_lanphypc_pch_lpt`: the PHY power-cycled through
/// its LANPHYPC pin, into a known state.
pub fn toggle_lanphypc<B: Bus>(bus: &mut B) {
    // The PHY's configuration counter: 50 ms.
    let fextnvm3 = bus.read(mac::FEXTNVM3) & !mac::FEXTNVM3_PHY_CFG_COUNTER_MASK;
    bus.write(mac::FEXTNVM3, fextnvm3 | mac::FEXTNVM3_PHY_CFG_COUNTER_50MSEC);
    // The value bit toggled.
    let mut ctrl = bus.read(mac::CTRL);
    ctrl |= mac::CTRL_LANPHYPC_OVERRIDE;
    ctrl &= !mac::CTRL_LANPHYPC_VALUE;
    bus.write(mac::CTRL, ctrl);
    flush(bus);
    delay(bus, 1);
    ctrl &= !mac::CTRL_LANPHYPC_OVERRIDE;
    bus.write(mac::CTRL, ctrl);
    flush(bus);
    // From the LPT on: up to 21 waits of 5 ms for the power cycle to be
    // done, then 30 ms.
    let mut count = 20;
    loop {
        delay(bus, 5);
        if bus.read(mac::CTRL_EXT) & mac::CTRL_EXT_LPCD != 0 || count == 0 {
            break;
        }
        count -= 1;
    }
    delay(bus, 30);
}

impl Phy {
    /// Linux's `e1000_phy_is_accessible_pchlan`, the flag held: the PHY's
    /// id read (twice at most); then, the ME absent, SMBus unforced in
    /// the PHY and the MAC.
    pub fn accessible<B: Bus>(&mut self, flag: &mut SwFlag<'_, B>, notes: &mut Notes) -> bool {
        let mut id = 0u32;
        for _ in 0..2 {
            let Ok(high) = self.read(flag, phy_reg::PHYSID1) else { continue };
            if high == 0xFFFF {
                continue;
            }
            id = u32::from(high) << 16;
            match self.read(flag, phy_reg::PHYSID2) {
                Ok(word) if word != 0xFFFF => {
                    id |= u32::from(word) & phy_reg::REVISION_MASK;
                    break;
                }
                _ => id = 0,
            }
        }
        if notes.phy_id != 0 {
            if notes.phy_id != id {
                return false;
            }
        } else if id != 0 {
            notes.phy_id = id;
        } else {
            // The LPT and later have no slow-MDIO retry: not accessible.
            return false;
        }
        if flag.bus().read(reg::FWSM) & mac::FWSM_FW_VALID == 0 {
            // e1000e_disable_phy_retry: switching the interface always
            // answers with an MDI error.
            self.retry_enabled = false;
            if let Ok(smb) = self.read(flag, phy_reg::CV_SMB_CTRL) {
                let _ = self.write(flag, phy_reg::CV_SMB_CTRL, smb & !phy_reg::CV_SMB_CTRL_FORCE_SMBUS);
            }
            // e1000e_enable_phy_retry.
            self.retry_enabled = true;
            let ctrl_ext = flag.bus().read(mac::CTRL_EXT);
            flag.bus().write(mac::CTRL_EXT, ctrl_ext & !mac::CTRL_EXT_FORCE_SMBUS);
        }
        true
    }
}

/// The PHY's start (`e1000_init_phy_workarounds_pchlan`), and the
/// resets and configuration it calls, in Linux v6.12's order.
pub struct Start<'a, B: Bus> {
    pub bus: &'a mut B,
    pub pch: Pch,
    pub phy: Phy,
    pub notes: Notes,
    /// Linux's `phy.type == e1000_phy_i217`: known once the PHY's id is
    /// (after this start); before it, unknown.
    pub i217: bool,
}

impl<B: Bus> Start<'_, B> {
    /// Linux's `e1000_init_phy_workarounds_pchlan`, for the LPT and later
    /// (every I219).
    pub fn phy_workarounds(&mut self) -> Result<(), Refusal> {
        // Gate automatic PHY configuration by hardware.
        gate_phy_config(self.bus, true);
        // The ULP state is not known: forcibly disabled. A failure is
        // warned about, and the start goes on.
        if self.disable_ulp(true).is_err() {
            self.notes.ulp_failed = true;
        }
        let mut blocked = false;
        let mut unreachable = false;
        {
            let mut flag = acquire(self.bus)?;
            // No guarantee the PHY is reachable yet: no retries.
            self.phy.retry_enabled = false;
            if !self.phy.accessible(&mut flag, &mut self.notes) {
                // Before toggling LANPHYPC, the MAC forced to SMBus, and
                // 50 ms for its retries to end.
                let ctrl_ext = flag.bus().read(mac::CTRL_EXT);
                flag.bus().write(mac::CTRL_EXT, ctrl_ext | mac::CTRL_EXT_FORCE_SMBUS);
                delay(flag.bus(), 50);
                if !self.phy.accessible(&mut flag, &mut self.notes) {
                    if reset_blocked(flag.bus()) {
                        // "Required LANPHYPC toggle blocked by ME".
                        blocked = true;
                    } else {
                        toggle_lanphypc(flag.bus());
                        if !self.phy.accessible(&mut flag, &mut self.notes) {
                            // The toggle brings the PHY out of SMBus: the
                            // MAC too.
                            let ctrl_ext = flag.bus().read(mac::CTRL_EXT);
                            flag.bus().write(mac::CTRL_EXT, ctrl_ext & !mac::CTRL_EXT_FORCE_SMBUS);
                            if !self.phy.accessible(&mut flag, &mut self.notes) {
                                unreachable = true;
                            }
                        }
                    }
                }
            }
            self.phy.retry_enabled = true;
        }
        if blocked {
            return Err(Refusal::PhyBlocked);
        }
        if unreachable {
            return Err(Refusal::PhyUnreachable);
        }
        if reset_blocked(self.bus) {
            // "Reset blocked by ME": not reset, and not an error.
            self.notes.reset_blocked = true;
            return Ok(());
        }
        // The PHY reset before any use of it (the generic reset: its type
        // is not known yet).
        self.phy_reset_generic()?;
        if reset_blocked(self.bus) {
            // "ME blocked access to PHY after reset".
            return Err(Refusal::PhyBlocked);
        }
        Ok(())
    }

    /// Linux's `e1000_reset_hw_ich8lan`, for the LPT and later: the card
    /// stopped from mastering the bus, its interrupts masked, receive and
    /// transmit off, then the global reset - with the PHY's, unless the
    /// ME blocks that - the flag held across it; then, if the PHY was
    /// reset, `get_cfg_done` and `post_phy_reset`.
    ///
    /// One difference: Linux resets even when the flag was not given
    /// (`ret_val` only decides whether it clears its note). That would
    /// be taking the PHY from the ME: refused here instead.
    pub fn reset_mac(&mut self) -> Result<(), Refusal> {
        // e1000e_disable_pcie_master: GIO_MASTER_DISABLE, and up to 800
        // waits of 100-200 us for the requests to end. Not ending is
        // only said in Linux; the reset goes on.
        let ctrl = self.bus.read(mac::CTRL);
        self.bus.write(mac::CTRL, ctrl | mac::CTRL_GIO_MASTER_DISABLE);
        wait(self.bus, 16, |bus| bus.read(mac::STATUS) & mac::STATUS_GIO_MASTER_ENABLE == 0);
        self.bus.write(mac::IMC, 0xFFFF_FFFF);
        self.bus.write(mac::RCTL, 0);
        self.bus.write(mac::TCTL, mac::TCTL_PSP);
        flush(self.bus);
        delay(self.bus, 10);
        let mut ctrl = self.bus.read(mac::CTRL);
        let phy_too = !reset_blocked(self.bus);
        if phy_too {
            ctrl |= mac::CTRL_PHY_RST;
        }
        let mut flag = acquire(self.bus)?;
        flag.bus().write(mac::CTRL, ctrl | mac::CTRL_RST);
        // No flush: it hangs the hardware here.
        delay(flag.bus(), 20);
        flag.reset_cleared();
        if phy_too {
            self.cfg_done()?;
            self.post_phy_reset()?;
        }
        self.bus.write(mac::IMC, 0xFFFF_FFFF);
        let _ = self.bus.read(mac::ICR);
        let kabgtxd = self.bus.read(mac::KABGTXD);
        self.bus.write(mac::KABGTXD, kabgtxd | mac::KABGTXD_BGSQLBIAS);
        Ok(())
    }

    /// One PHY register, with the flag taken and given back around it
    /// (Linux's `e1e_rphy`).
    fn read_phy(&mut self, offset: u32) -> Result<u16, Refusal> {
        let mut flag = acquire(self.bus)?;
        self.phy.read(&mut flag, offset).map_err(|_| Refusal::PhyUnreachable)
    }

    /// `e1e_wphy`.
    fn write_phy(&mut self, offset: u32, data: u16) -> Result<(), Refusal> {
        let mut flag = acquire(self.bus)?;
        self.phy.write(&mut flag, offset, data).map_err(|_| Refusal::PhyUnreachable)
    }

    /// Linux's `e1000_init_hw_ich8lan` with `e1000e_reset`'s flow control
    /// values for the PCH2 and later at an MTU of 1500 (pause and refresh
    /// 0xFFFF, high water 0x5C20, low 0x5048, XON sent, full flow
    /// control): the card ready for its rings, `address` in RAR 0.
    /// Not done: the identification LED (`id_led_init`, for ethtool's
    /// "identify"; its failure is not fatal in Linux either).
    pub fn init_hw(&mut self, address: [u8; 6]) -> Result<(), Refusal> {
        self.initialize_hw_bits();
        // e1000e_init_rx_addrs: RAR 0 the card's address, the rest
        // cleared (the legacy rings' code writes RAR 0 again, the same).
        let low = u32::from_le_bytes([address[0], address[1], address[2], address[3]]);
        let high = u32::from(u16::from_le_bytes([address[4], address[5]])) | crate::reg::RAH_VALID;
        self.bus.write(crate::reg::RAL0, low);
        self.bus.write(crate::reg::RAH0, high);
        // The MTA zeroed.
        for i in 0..crate::reg::MTA_WORDS {
            self.bus.write(crate::reg::MTA + 4 * i, 0);
        }
        // Link and flow control. Its result is what init_hw returns, but
        // what follows is done either way, as in Linux.
        let link = self.setup_link();
        for txdctl in [mac::TXDCTL0, mac::TXDCTL1] {
            let mut value = self.bus.read(txdctl);
            value = (value & !mac::TXDCTL_WTHRESH) | mac::TXDCTL_FULL_TX_DESC_WB;
            value = (value & !mac::TXDCTL_PTHRESH) | mac::TXDCTL_MAX_TX_DESC_PREFETCH;
            self.bus.write(txdctl, value);
        }
        // e1000e_set_pcie_no_snoop(hw, ~PCIE_NO_SNOOP_ALL). GCR's six low
        // bits are *no-snoop* requests (defines.h: RXD, RXDSCW, RXDSCR,
        // TXD, TXDSCW, TXDSCR - receive and transmit data, descriptor
        // writes and reads). They are cleared, so every DMA of the card
        // snoops the CPU's caches: our cached rings and buffers stay
        // right with no flushing (as rtl8168 requires of its bridge).
        // Only the ICH8 (`PCIE_ICH8_SNOOP_ALL`) has the opposite
        // polarity, and no I219 is one. Linux's `|=` of the same value
        // also sets every other GCR bit; kept exactly, as the value every
        // I219 under Linux runs with. A test checks the six stay clear.
        let gcr = self.bus.read(mac::GCR);
        self.bus.write(mac::GCR, (gcr & !mac::GCR_NO_SNOOP_ALL) | !mac::GCR_NO_SNOOP_ALL);
        if matches!(self.pch, Pch::Tgp | Pch::Adp | Pch::Mtp) {
            // TGP's packet loss: the DMA clock not gated.
            let fflt = self.bus.read(mac::FFLT_DBG);
            self.bus.write(mac::FFLT_DBG, fflt | mac::FFLT_DBG_DONT_GATE_WAKE_DMA_CLK);
        }
        let ctrl_ext = self.bus.read(mac::CTRL_EXT);
        self.bus.write(mac::CTRL_EXT, ctrl_ext | mac::CTRL_EXT_RO_DIS);
        // The statistics cleared by reading them: the legacy code's
        // counters are read as they are needed; nothing here relies on
        // them starting at 0. (Linux's e1000_clear_hw_cntrs_ich8lan.)
        link
    }

    /// Linux's `e1000_initialize_hw_bits_ich8lan`, the LPT and later.
    fn initialize_hw_bits(&mut self) {
        let bus = &mut *self.bus;
        let set = |bus: &mut B, register: usize, bits: u32| {
            let value = bus.read(register);
            bus.write(register, value | bits);
        };
        set(bus, mac::CTRL_EXT, (1 << 22) | mac::CTRL_EXT_PHYPDEN);
        set(bus, mac::TXDCTL0, 1 << 22);
        set(bus, mac::TXDCTL1, 1 << 22);
        set(bus, mac::TARC0, (1 << 23) | (1 << 24) | (1 << 26) | (1 << 27));
        let mut tarc1 = bus.read(mac::TARC1);
        if bus.read(mac::TCTL) & mac::TCTL_MULR != 0 {
            tarc1 &= !(1 << 28);
        } else {
            tarc1 |= 1 << 28;
        }
        bus.write(mac::TARC1, tarc1 | (1 << 24) | (1 << 26) | (1 << 30));
        set(bus, mac::RFCTL, mac::RFCTL_NFSW_DIS | mac::RFCTL_NFSR_DIS);
        set(bus, mac::PBECCSTS, mac::PBECCSTS_ECC_ENABLE);
        set(bus, mac::CTRL, mac::CTRL_MEHE);
    }

    /// Linux's `e1000_setup_link_ich8lan` (full flow control), with
    /// `e1000_setup_copper_link_pch_lpt`, `e1000_copper_link_setup_82577`,
    /// `e1000_set_master_slave_mode` (automatic), `e1000e_setup_copper_link`
    /// (auto-negotiation: `e1000_copper_link_autoneg`,
    /// `e1000_phy_setup_autoneg`, every speed but 1000 half) and
    /// `e1000e_set_fc_watermarks`. Link is not waited for: whether it
    /// came up is asked later, as Linux does.
    fn setup_link(&mut self) -> Result<(), Refusal> {
        if reset_blocked(self.bus) {
            return Ok(());
        }
        // e1000_setup_copper_link_pch_lpt.
        let ctrl = self.bus.read(mac::CTRL);
        self.bus.write(mac::CTRL, (ctrl | mac::CTRL_SLU) & !(mac::CTRL_FRCSPD | mac::CTRL_FRCDPX));
        // e1000_copper_link_setup_82577: CRS on transmit, downshift,
        // automatic MDI/MDI-X, master or slave automatic.
        let cfg = self.read_phy(phy_reg::I82577_CFG_REG)?;
        self.write_phy(phy_reg::I82577_CFG_REG, cfg | phy_reg::I82577_CFG_ASSERT_CRS_ON_TX | phy_reg::I82577_CFG_ENABLE_DOWNSHIFT)?;
        let ctrl2 = self.read_phy(phy_reg::I82577_PHY_CTRL_2)?;
        self.write_phy(phy_reg::I82577_PHY_CTRL_2, (ctrl2 & !phy_reg::I82577_PHY_CTRL2_MDIX_CFG_MASK) | phy_reg::I82577_PHY_CTRL2_AUTO_MDI_MDIX)?;
        let ms = self.read_phy(phy_reg::MII_CTRL1000)?;
        self.write_phy(phy_reg::MII_CTRL1000, ms & !phy_reg::CTL1000_ENABLE_MASTER)?;
        // e1000_phy_setup_autoneg: 10 and 100 both ways, 1000 full, and
        // both pause bits (full flow control).
        let mut advertise = self.read_phy(phy_reg::MII_ADVERTISE)?;
        let mut ctrl1000 = self.read_phy(phy_reg::MII_CTRL1000)?;
        advertise &= !(phy_reg::ADVERTISE_100FULL | phy_reg::ADVERTISE_100HALF | phy_reg::ADVERTISE_10FULL | phy_reg::ADVERTISE_10HALF);
        ctrl1000 &= !(phy_reg::ADVERTISE_1000HALF | phy_reg::ADVERTISE_1000FULL);
        advertise |= phy_reg::ADVERTISE_10HALF | phy_reg::ADVERTISE_10FULL | phy_reg::ADVERTISE_100HALF | phy_reg::ADVERTISE_100FULL;
        ctrl1000 |= phy_reg::ADVERTISE_1000FULL;
        advertise |= phy_reg::ADVERTISE_PAUSE_ASYM | phy_reg::ADVERTISE_PAUSE_CAP;
        self.write_phy(phy_reg::MII_ADVERTISE, advertise)?;
        self.write_phy(phy_reg::MII_CTRL1000, ctrl1000)?;
        // Auto-negotiation enabled and restarted.
        let bmcr = self.read_phy(phy_reg::MII_BMCR)?;
        self.write_phy(phy_reg::MII_BMCR, bmcr | phy_reg::BMCR_ANENABLE | phy_reg::BMCR_ANRESTART)?;
        // (e1000e_phy_has_link_generic's short look, and what follows a
        // link already up, are left to the legacy code's link checks.)
        // Flow control: the pause time in the MAC, the refresh time and
        // (an I217-type PHY) the pause time in the PHY, the watermarks.
        self.bus.write(mac::FCTTV, 0xFFFF);
        if self.i217 {
            self.bus.write(mac::FCRTV_PCH, 0xFFFF);
            self.write_phy(phy_reg::FC_PAUSE_TIME, 0xFFFF)?;
        }
        self.bus.write(mac::FCRTL, 0x5048 | mac::FCRTL_XONE);
        self.bus.write(mac::FCRTH, 0x5C20);
        Ok(())
    }

    /// Linux's `e1000e_reset` for the PCH2 and later at an MTU of 1500,
    /// the parts that touch the card: PBA 26 KB for receive, the rings
    /// flushed if the hardware asks (`e1000_flush_desc_rings`, the SPT
    /// and later - every I219 here), `reset_mac`, DRV_LOAD (the ME told
    /// the driver has the card: every LPT and later board has AMT with
    /// CTRL_EXT's bit), WUC 0, `init_hw`, VET 0x8100. A failure of
    /// `init_hw` is returned (Linux logs "Hardware Error" and goes on;
    /// the program does the same with what it is told).
    /// Not done: EEE advertisement (later, agreed), and powering the PHY
    /// down when the interface is not up (the program starts it up).
    pub fn reset(&mut self, rings: &mut impl Rings, address: [u8; 6]) -> Result<(), Refusal> {
        self.bus.write(mac::PBA, 26);
        self.flush_desc_rings(rings);
        self.reset_mac()?;
        let ctrl_ext = self.bus.read(mac::CTRL_EXT);
        self.bus.write(mac::CTRL_EXT, ctrl_ext | mac::CTRL_EXT_DRV_LOAD);
        self.bus.write(mac::WUC, 0);
        let result = self.init_hw(address);
        self.bus.write(mac::VET, 0x8100);
        result
    }

    /// Linux's `e1000_flush_desc_rings`, with `e1000_flush_tx_ring` and
    /// `e1000_flush_rx_ring`: on the SPT and later, a ring the hardware
    /// says is hung is flushed before the reset, or the reset can hang.
    fn flush_desc_rings(&mut self, rings: &mut impl Rings) {
        let nvm11 = self.bus.read(mac::FEXTNVM11);
        self.bus.write(mac::FEXTNVM11, nvm11 | mac::FEXTNVM11_DISABLE_MULR_FIX);
        let tdlen = self.bus.read(crate::reg::TDLEN);
        if rings.hang_state() & mac::FLUSH_DESC_REQUIRED == 0 || tdlen == 0 {
            return;
        }
        // e1000_flush_tx_ring: one descriptor sent.
        let tctl = self.bus.read(mac::TCTL);
        self.bus.write(mac::TCTL, tctl | crate::reg::TCTL_EN);
        // In the ring as long as TDLEN says - its owner's, which may have
        // been another driver's with fewer descriptors (Linux counts its
        // own ring's) - and never past this driver's memory.
        let count = (tdlen as usize / crate::desc::SIZE).clamp(1, crate::TX_DESCRIPTORS) as u32;
        let tdt = self.bus.read(crate::reg::TDT) % count;
        let next = rings.put_flush_descriptor(tdt) % count;
        self.bus.write(crate::reg::TDT, next);
        delay(self.bus, 1);
        if rings.hang_state() & mac::FLUSH_DESC_REQUIRED == 0 {
            return;
        }
        // e1000_flush_rx_ring: receive off, the thresholds set (prefetch
        // 31, host 1, counted in descriptors), receive on a moment, off.
        let rctl = self.bus.read(mac::RCTL);
        self.bus.write(mac::RCTL, rctl & !crate::reg::RCTL_EN);
        flush(self.bus);
        delay(self.bus, 1);
        let rxdctl = (self.bus.read(mac::RXDCTL0) & 0xFFFF_C000) | 0x1F | (1 << 8) | mac::RXDCTL_THRESH_UNIT_DESC;
        self.bus.write(mac::RXDCTL0, rxdctl);
        self.bus.write(mac::RCTL, rctl | crate::reg::RCTL_EN);
        flush(self.bus);
        delay(self.bus, 1);
        self.bus.write(mac::RCTL, rctl & !crate::reg::RCTL_EN);
    }

    /// Linux's `e1000_disable_ulp_lpt_lp`: the PHY out of Ultra Low Power.
    pub fn disable_ulp(&mut self, force: bool) -> Result<(), Refusal> {
        if self.bus.read(reg::FWSM) & mac::FWSM_FW_VALID != 0 {
            // The ME's: it is asked to undo ULP, and waited for.
            if force {
                let h2me = self.bus.read(mac::H2ME);
                self.bus.write(mac::H2ME, (h2me & !mac::H2ME_ULP) | mac::H2ME_ENFORCE_SETTINGS);
            }
            // Up to 2.5 s for ULP_CFG_DONE to clear; over 1 s is the
            // firmware's bug, said.
            let mut i = 0;
            while self.bus.read(reg::FWSM) & mac::FWSM_ULP_CFG_DONE != 0 {
                if i == 250 {
                    return Err(Refusal::Ulp);
                }
                i += 1;
                if i > 100 {
                    self.notes.ulp_slow = true;
                }
                delay(self.bus, 10);
            }
            let h2me = self.bus.read(mac::H2ME);
            if force {
                self.bus.write(mac::H2ME, h2me & !mac::H2ME_ENFORCE_SETTINGS);
            } else {
                self.bus.write(mac::H2ME, h2me & !mac::H2ME_ULP);
            }
            return Ok(());
        }
        let result = {
            let mut flag = acquire(self.bus)?;
            if force {
                toggle_lanphypc(flag.bus());
            }
            self.phy.retry_enabled = false;
            Self::ulp_off_in_phy(&mut self.phy, &mut flag)
        };
        if force {
            // e1000_phy_hw_reset: its result not looked at, as in Linux.
            let _ = self.phy_reset();
            delay(self.bus, 50);
        }
        result
    }

    /// `e1000_disable_ulp_lpt_lp`'s part with the flag held: SMBus
    /// unforced in the PHY and the MAC, K1 back on, ULP's configuration
    /// cleared and committed, SMBus release on PERST# allowed again.
    fn ulp_off_in_phy(phy: &mut Phy, flag: &mut SwFlag<'_, B>) -> Result<(), Refusal> {
        let smb = match phy.read(flag, phy_reg::CV_SMB_CTRL) {
            Ok(smb) => smb,
            Err(_) => {
                // The MAC may be in PCIe mode: SMBus forced for a moment.
                let ctrl_ext = flag.bus().read(mac::CTRL_EXT);
                flag.bus().write(mac::CTRL_EXT, ctrl_ext | mac::CTRL_EXT_FORCE_SMBUS);
                delay(flag.bus(), 50);
                phy.read(flag, phy_reg::CV_SMB_CTRL).map_err(|_| Refusal::PhyUnreachable)?
            }
        };
        let _ = phy.write(flag, phy_reg::CV_SMB_CTRL, smb & !phy_reg::CV_SMB_CTRL_FORCE_SMBUS);
        phy.retry_enabled = true;
        let ctrl_ext = flag.bus().read(mac::CTRL_EXT);
        flag.bus().write(mac::CTRL_EXT, ctrl_ext & !mac::CTRL_EXT_FORCE_SMBUS);
        let pm = phy.read(flag, phy_reg::HV_PM_CTRL).map_err(|_| Refusal::PhyUnreachable)?;
        let _ = phy.write(flag, phy_reg::HV_PM_CTRL, pm | phy_reg::HV_PM_CTRL_K1_ENABLE);
        let ulp = phy.read(flag, phy_reg::I218_ULP_CONFIG1).map_err(|_| Refusal::PhyUnreachable)? & !phy_reg::ULP_CLEARED;
        let _ = phy.write(flag, phy_reg::I218_ULP_CONFIG1, ulp);
        let _ = phy.write(flag, phy_reg::I218_ULP_CONFIG1, ulp | phy_reg::ULP_START);
        let fextnvm7 = flag.bus().read(mac::FEXTNVM7);
        flag.bus().write(mac::FEXTNVM7, fextnvm7 & !mac::FEXTNVM7_DISABLE_SMB_PERST);
        Ok(())
    }

    /// Linux's `e1000_phy_hw_reset_ich8lan` (the 82579's gating is not an
    /// I219's): the generic reset, then the work after it.
    pub fn phy_reset(&mut self) -> Result<(), Refusal> {
        self.phy_reset_generic()?;
        self.post_phy_reset()
    }

    /// Linux's `e1000e_phy_hw_reset_generic`: unless the ME blocks it,
    /// PHY_RST pulsed with the flag held, then `e1000_get_cfg_done_ich8lan`.
    pub fn phy_reset_generic(&mut self) -> Result<(), Refusal> {
        if reset_blocked(self.bus) {
            return Ok(());
        }
        {
            let mut flag = acquire(self.bus)?;
            let bus = flag.bus();
            let ctrl = bus.read(mac::CTRL);
            bus.write(mac::CTRL, ctrl | mac::CTRL_PHY_RST);
            flush(bus);
            // reset_delay_us: 100.
            delay(bus, 1);
            bus.write(mac::CTRL, ctrl);
            flush(bus);
            delay(bus, 1);
        }
        self.cfg_done()
    }

    /// Linux's `e1000_get_cfg_done_ich8lan`: 10 ms
    /// (`e1000e_get_cfg_done_generic`), LAN_INIT_DONE waited for and
    /// cleared (`e1000_lan_init_done_ich8lan`, at most 1500 waits of
    /// 100-200 us), PHYRA cleared, and a valid NVM bank there.
    fn cfg_done(&mut self) -> Result<(), Refusal> {
        delay(self.bus, 10);
        wait(self.bus, 30, |bus| bus.read(mac::STATUS) & mac::STATUS_LAN_INIT_DONE != 0);
        let status = self.bus.read(mac::STATUS);
        self.bus.write(mac::STATUS, status & !mac::STATUS_LAN_INIT_DONE);
        let status = self.bus.read(mac::STATUS);
        if status & mac::STATUS_PHYRA != 0 {
            self.bus.write(mac::STATUS, status & !mac::STATUS_PHYRA);
        }
        let size = bank_words(self.bus);
        valid_bank(self.bus, size).map(|_| ())
    }

    /// Linux's `e1000_post_phy_reset_ich8lan`, the LPT and later: unless
    /// the ME blocks it, 10 ms, the host wake-up bit cleared, the LCD
    /// configured from the NVM, and the OEM bits.
    fn post_phy_reset(&mut self) -> Result<(), Refusal> {
        if reset_blocked(self.bus) {
            return Ok(());
        }
        delay(self.bus, 10);
        // e1e_rphy and e1e_wphy: each with the flag taken and given back;
        // their results not looked at, as in Linux.
        let port = match acquire(self.bus) {
            Ok(mut flag) => self.phy.read(&mut flag, phy_reg::BM_PORT_GEN_CFG).ok(),
            Err(_) => None,
        };
        if let Some(port) = port {
            if let Ok(mut flag) = acquire(self.bus) {
                let _ = self.phy.write(&mut flag, phy_reg::BM_PORT_GEN_CFG, port & !phy_reg::BM_WUC_HOST_WU_BIT);
            }
        }
        self.sw_lcd_config()?;
        self.oem_bits_config(true)
    }

    /// Linux's `e1000_sw_lcd_config_ich8lan`, the PCH's way: if the NVM
    /// says software configures the PHY (FEXTNVM's SW_CONFIG_ICH8M), the
    /// SMBus address and LEDs, then each (register, value) pair of the
    /// NVM's extended configuration region written to the PHY. The NVM
    /// only read.
    fn sw_lcd_config(&mut self) -> Result<(), Refusal> {
        let mut flag = acquire(self.bus)?;
        if flag.bus().read(mac::FEXTNVM) & mac::FEXTNVM_SW_CONFIG_ICH8M == 0 {
            return Ok(());
        }
        let extcnf = flag.bus().read(reg::EXTCNF_CTRL);
        let size = (flag.bus().read(mac::EXTCNF_SIZE) & mac::EXTCNF_SIZE_EXT_PCIE_LENGTH_MASK) >> 16;
        if size == 0 {
            return Ok(());
        }
        let base = (extcnf & mac::EXTCNF_CTRL_EXT_CNF_POINTER_MASK) >> 16;
        // After the PCH's first: software sets the SMBus address and LEDs.
        Self::write_smbus_addr(&mut self.phy, self.i217, &mut flag).map_err(|_| Refusal::PhyUnreachable)?;
        let leds = flag.bus().read(mac::LEDCTL) as u16;
        self.phy.write(&mut flag, phy_reg::HV_LED_CONFIG, leds).map_err(|_| Refusal::PhyUnreachable)?;
        // The region's address is in dwords.
        let words = base << 1;
        let mut page = 0u32;
        for i in 0..size {
            let data = nvm_word(flag.bus(), words + i * 2)?;
            let register = u32::from(nvm_word(flag.bus(), words + i * 2 + 1)?);
            if register == mdi::PAGE_SELECT {
                page = u32::from(data);
                continue;
            }
            let offset = (register & mdi::MAX_REG) | page;
            self.phy.write(&mut flag, offset, data).map_err(|error| match error {
                PhyError::Page(page) => Refusal::PhyPage(page),
                PhyError::Mdi => Refusal::PhyUnreachable,
            })?;
        }
        Ok(())
    }

    /// Linux's `e1000_write_smbus_addr`: STRAP's SMBus address into the
    /// PHY, PEC and valid set; and on an I217-type PHY (known only after
    /// the start), its frequency.
    fn write_smbus_addr(phy: &mut Phy, i217: bool, flag: &mut SwFlag<'_, B>) -> Result<(), PhyError> {
        let strap = flag.bus().read(reg::STRAP);
        let freq = (strap & mac::STRAP_SMT_FREQ_MASK) >> mac::STRAP_SMT_FREQ_SHIFT;
        let address = (strap & mac::STRAP_SMBUS_ADDRESS_MASK) >> mac::STRAP_SMBUS_ADDRESS_SHIFT;
        let mut data = phy.read(flag, phy_reg::HV_SMB_ADDR)?;
        data &= !phy_reg::HV_SMB_ADDR_MASK;
        data |= address as u16;
        data |= phy_reg::HV_SMB_ADDR_PEC_EN | phy_reg::HV_SMB_ADDR_VALID;
        if i217 && freq != 0 {
            let freq = freq - 1;
            data &= !phy_reg::HV_SMB_ADDR_FREQ_MASK;
            data |= ((freq & 1) << phy_reg::HV_SMB_ADDR_FREQ_LOW_SHIFT) as u16;
            data |= ((freq & 2) << (phy_reg::HV_SMB_ADDR_FREQ_HIGH_SHIFT - 1)) as u16;
        }
        phy.write(flag, phy_reg::HV_SMB_ADDR, data)
    }

    /// Linux's `e1000_oem_bits_config_ich8lan`: PHY_CTRL's gigabit-off
    /// and low-power-link bits copied to the PHY's OEM bits, and
    /// auto-negotiation restarted unless the ME blocks the PHY.
    pub fn oem_bits_config(&mut self, d0: bool) -> Result<(), Refusal> {
        let mut flag = acquire(self.bus)?;
        if flag.bus().read(mac::FEXTNVM) & mac::FEXTNVM_SW_CONFIG_ICH8M == 0 {
            return Ok(());
        }
        let control = flag.bus().read(mac::PHY_CTRL);
        let mut oem = self.phy.read(&mut flag, phy_reg::HV_OEM_BITS).map_err(|_| Refusal::PhyUnreachable)?;
        oem &= !(phy_reg::HV_OEM_BITS_GBE_DIS | phy_reg::HV_OEM_BITS_LPLU);
        if d0 {
            if control & mac::PHY_CTRL_GBE_DISABLE != 0 {
                oem |= phy_reg::HV_OEM_BITS_GBE_DIS;
            }
            if control & mac::PHY_CTRL_D0A_LPLU != 0 {
                oem |= phy_reg::HV_OEM_BITS_LPLU;
            }
        }
        // (D3's bits: for suspend, not used yet.)
        if !reset_blocked(flag.bus()) {
            oem |= phy_reg::HV_OEM_BITS_RESTART_AN;
        }
        self.phy.write(&mut flag, phy_reg::HV_OEM_BITS, oem).map_err(|_| Refusal::PhyUnreachable)
    }
}

#[cfg(test)]
mod tests;

/// The PHY id an I217-type PHY gives, its revision masked off (Linux's
/// `I217_E_PHY_ID`: every I219's PHY gives it).
pub const I217_E_PHY_ID: u32 = 0x0154_00A0;

/// Linux's `e1000_read_mac_addr_generic` (nvm.c; the ICH family has no
/// read_mac_addr of its own): the address is RAR 0, which the reset
/// loaded from the NVM. Refused unless `is_valid_ether_addr` would
/// take it: not all zeros, not a group address.
pub fn address<B: Bus>(bus: &mut B) -> Result<[u8; 6], Refusal> {
    let low = bus.read(legacy::RAL0).to_le_bytes();
    let high = bus.read(legacy::RAH0).to_le_bytes();
    let address = [low[0], low[1], low[2], low[3], high[0], high[1]];
    if address == [0; 6] || address[0] & 1 != 0 {
        return Err(Refusal::Address(address));
    }
    Ok(address)
}

/// An I219 started, in Linux's order (`e1000_probe`, then `e1000e_reset`
/// as `e1000_open` does it):
///
///   1. the NVM read and its checksum checked - only read, before any
///      write to the card (Linux checks it after its first reset; read
///      only either way, so first here: a bad NVM refuses an untouched
///      card);
///   2. the PHY's start (`e1000_init_phy_workarounds_pchlan`, in
///      `e1000_init_phy_params_pchlan`), then its type from its id;
///   3. the MAC's reset (`reset_hw`, in the probe);
///   4. the address from RAR 0, refused if invalid;
///   5. the whole reset (`e1000e_reset`).
///
/// Returns the address, and what Linux would only have warned about.
pub fn start<B: Bus>(bus: &mut B, pch: Pch, rings: &mut impl Rings) -> Result<([u8; 6], Notes), Refusal> {
    read_nvm(bus)?;
    let mut start = Start { bus, pch, phy: Phy::new(pch), notes: Notes::default(), i217: false };
    start.phy_workarounds()?;
    start.i217 = start.notes.phy_id & 0xFFFF_FFF0 == I217_E_PHY_ID;
    start.reset_mac()?;
    let address = address(start.bus)?;
    start.reset(rings, address)?;
    Ok((address, start.notes))
}

/// The rings, for the start: the transmit ring in `dma`, as `Card` lays
/// it out, and the PCI configuration word that says a flush is needed.
pub struct DmaRings<'a, F: FnMut() -> u16> {
    pub dma: &'a mut Dma,
    pub hang_state: F,
}

impl<F: FnMut() -> u16> Rings for DmaRings<'_, F> {
    fn hang_state(&mut self) -> u16 {
        (self.hang_state)()
    }

    /// Linux's `e1000_flush_tx_ring` descriptor: its buffer is the ring
    /// itself (any memory the card may read), 512 bytes, FCS inserted.
    fn put_flush_descriptor(&mut self, at: u32) -> u32 {
        let at = at as usize % TX_DESCRIPTORS;
        let offset = layout::TX_RING + at * desc::SIZE;
        let ring = self.dma.physical(layout::TX_RING);
        self.dma.write_bytes(offset, &ring.to_le_bytes());
        self.dma.write_bytes(offset + 8, &(mac::TXD_CMD_IFCS | mac::FLUSH_LENGTH).to_le_bytes());
        self.dma.write_bytes(offset + 12, &[0; 4]);
        fence(Ordering::SeqCst);
        ((at + 1) % TX_DESCRIPTORS) as u32
    }
}

/// The collision threshold and distance Linux's `e1000_configure_tx`
/// and `e1000e_config_collision_dist_generic` set: 15, and 63 (full
/// duplex); and their fields' masks; and RTLC (late collisions resent).
const TCTL_CT_MASK: u32 = 0xFF << 4;
const TCTL_COLD_MASK: u32 = 0x3FF << 12;
const TCTL_RTLC: u32 = 0x0100_0000;
const TCTL_CT_15_COLD_63: u32 = (15 << 4) | (63 << 12);

/// The rings of an I219 that `start` has reset and set up: the
/// legacy `Card::start`'s steps 4 and 5 - the same rings, buffers,
/// descriptors and receive control - without its step 1 (its reset is
/// not the I219's: no flag, no PHY), step 2 (the address is given), or
/// step 3 (`init_hw` set link and the MTA). Two things as Linux's
/// e1000e does them instead: TIPG is not written (the I219's own
/// default), and TCTL is read and changed (`e1000_configure_tx`).
/// `Card::start` itself is not touched (K5: the QEMU path unchanged).
pub fn rings<B: Bus>(bus: B, dma: Dma, address: [u8; 6]) -> Result<Card<B>, &'static str> {
    if dma.size < layout::NEEDED || !dma.physical.is_multiple_of(layout::PAGE as u64) {
        return Err("too little DMA memory, or not page-aligned");
    }
    // No MSI-X vectors set up (k79-nic-msix-1's field): the I219 uses
    // the one line, as at its start (night-b17's merge, devices.md K).
    let mut card = Card { bus, dma, rx_next: 0, rx_discarding: false, tx_tail: 0, tx_clean: 0, segmenting: false, untold: 0, batching: false, rx_untold: 0, rx_batching: false, msix_mask: 0, address };
    for n in 0..RX_DESCRIPTORS {
        let at = layout::RX_RING + n * desc::SIZE;
        let buffer = card.dma.physical(layout::RX_BUFFERS + n * BUFFER);
        card.dma.write_bytes(at, &buffer.to_le_bytes());
        card.dma.write_bytes(at + 8, &[0; 8]);
    }
    for n in 0..TX_DESCRIPTORS {
        card.dma.write_bytes(layout::TX_RING + n * desc::SIZE, &[0; 16]);
    }
    fence(Ordering::SeqCst);
    let bus = &mut card.bus;
    let rx = card.dma.physical(layout::RX_RING);
    bus.write(legacy::RDBAL, rx as u32);
    bus.write(legacy::RDBAH, (rx >> 32) as u32);
    bus.write(legacy::RDLEN, (RX_DESCRIPTORS * desc::SIZE) as u32);
    bus.write(legacy::RDH, 0);
    bus.write(legacy::RDT, (RX_DESCRIPTORS - 1) as u32);
    bus.write(legacy::RXCSUM, legacy::RXCSUM_IPOFLD | legacy::RXCSUM_TUOFLD);
    bus.write(legacy::RCTL, legacy::RCTL_EN | legacy::RCTL_BAM | legacy::RCTL_SECRC);
    let tx = card.dma.physical(layout::TX_RING);
    bus.write(legacy::TDBAL, tx as u32);
    bus.write(legacy::TDBAH, (tx >> 32) as u32);
    bus.write(legacy::TDLEN, (TX_DESCRIPTORS * desc::SIZE) as u32);
    bus.write(legacy::TDH, 0);
    bus.write(legacy::TDT, 0);
    let tctl = bus.read(legacy::TCTL) & !(TCTL_CT_MASK | TCTL_COLD_MASK);
    bus.write(legacy::TCTL, tctl | legacy::TCTL_EN | legacy::TCTL_PSP | TCTL_RTLC | TCTL_CT_15_COLD_63);
    Ok(card)
}
