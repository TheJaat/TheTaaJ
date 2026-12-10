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

use crate::Bus;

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
            let op = match write {
                Some(data) => u32::from(data) | mdi::OP_WRITE,
                None => mdi::OP_READ,
            };
            bus.write(mdi::MDIC, op | (register << mdi::REG_SHIFT) | (self.addr << mdi::PHY_SHIFT));
            let mut mdic = 0;
            wait(bus, MDI_WAIT, |bus| {
                mdic = bus.read(mdi::MDIC);
                mdic & mdi::READY != 0
            });
            let good = mdic & mdi::READY != 0 && mdic & mdi::ERROR == 0 && (mdic & mdi::REG_MASK) >> mdi::REG_SHIFT == register;
            if good {
                return Ok(mdic as u16);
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

#[cfg(test)]
mod tests;
