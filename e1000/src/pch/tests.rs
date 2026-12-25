//! The PCH's start, against a simulated I219: its semaphore with a
//! Management Engine that may hold it, and its flash controller (the
//! SPT's, in the MAC's registers) in front of an NVM image. The
//! simulator panics if a cycle other than a read is ever started, or a
//! write reaches the flash: the driver must never write the NVM.

use super::*;
use std::collections::HashMap;
use std::vec::Vec;

#[derive(Default)]
struct Pch {
    registers: HashMap<usize, u32>,
    flash: Vec<u8>,
    time: u64,
    /// The ME holds its half: the software flag never sticks.
    me_holds: bool,
    /// Someone set the software flag and never cleared it.
    left_set: bool,
    descriptor_invalid: bool,
    /// Cycles that end in an error before one works; u32::MAX: all do.
    failing_cycles: u32,
    /// Cycles never end.
    hung: bool,
    /// A cycle was running when the driver came (ends after `busy` ticks).
    busy_until: u64,
    cycles: u32,
    flag_writes: Vec<u32>,
    /// FWSM, if not the semaphore tests' default; and ULP_CFG_DONE set
    /// in it until this tick.
    fwsm: Option<u32>,
    ulp_done_until: u64,
    /// CTRL's PHY_RST pulses seen.
    phy_resets: u32,
    /// LANPHYPC toggles seen (OVERRIDE set, then cleared).
    toggles: u32,
    /// LANPHYPC's power cycle never said done (CTRL_EXT's LPCD).
    no_lpcd: bool,
    /// The ME blocks the PHY once it has been reset this often.
    blocks_after: Option<u32>,
    global_resets: u32,
    reset_with_flag: bool,
}

impl Bus for Pch {
    fn read(&mut self, register: usize) -> u32 {
        match register {
            reg::EXTCNF_CTRL => {
                let mut value = *self.registers.get(&register).unwrap_or(&0);
                if self.left_set {
                    value |= reg::EXTCNF_CTRL_SWFLAG;
                }
                value
            }
            reg::FWSM => {
                let mut fwsm = self.fwsm.unwrap_or(0x0000_8043);
                if self.blocks_after.is_some_and(|n| self.phy_resets >= n) {
                    fwsm &= !mac::FWSM_RSPCIPHY;
                }
                if self.time < self.ulp_done_until {
                    fwsm | mac::FWSM_ULP_CFG_DONE
                } else {
                    fwsm & !mac::FWSM_ULP_CFG_DONE
                }
            }
            reg::HSFSTS => {
                let mut status = *self.registers.get(&register).unwrap_or(&0) & 0xFFFF_0000 | self.status();
                if self.time < self.busy_until {
                    status |= reg::FLCINPROG;
                }
                status
            }
            _ => *self.registers.get(&register).unwrap_or(&0),
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        match register {
            reg::EXTCNF_CTRL => {
                self.flag_writes.push(value);
                let value = if self.me_holds { value & !reg::EXTCNF_CTRL_SWFLAG } else { value };
                self.registers.insert(register, value);
            }
            reg::HSFSTS => {
                // The low half: status, its three error and done bits
                // written as 1 to clear. The high half: control.
                let low = value & 0xFFFF;
                let mut status = self.status();
                status &= !(low & (reg::FLCDONE | reg::FLCERR | reg::DAEL));
                let control = value >> 16;
                assert_eq!(control & reg::FLCYCLE_MASK, 0, "a flash cycle other than a read: {control:#x}");
                if control & reg::FLCGO != 0 {
                    status = self.cycle(status);
                }
                self.registers.insert(register, (control & !reg::FLCGO) << 16 | status);
            }
            reg::FDATA0 => panic!("a write to the flash's data register"),
            mac::CTRL => {
                let before = *self.registers.get(&register).unwrap_or(&0);
                if value & mac::CTRL_RST != 0 {
                    // The global reset: the flag cleared by the hardware,
                    // the bit itself clearing.
                    self.global_resets += 1;
                    let extcnf = *self.registers.get(&reg::EXTCNF_CTRL).unwrap_or(&0);
                    self.reset_with_flag = extcnf & reg::EXTCNF_CTRL_SWFLAG != 0;
                    self.registers.insert(reg::EXTCNF_CTRL, extcnf & !reg::EXTCNF_CTRL_SWFLAG);
                    if value & mac::CTRL_PHY_RST != 0 {
                        self.phy_resets += 1;
                    }
                    self.registers.insert(register, value & !(mac::CTRL_RST | mac::CTRL_PHY_RST));
                    return;
                }
                if value & mac::CTRL_PHY_RST != 0 {
                    self.phy_resets += 1;
                }
                if before & mac::CTRL_LANPHYPC_OVERRIDE != 0 && value & mac::CTRL_LANPHYPC_OVERRIDE == 0 {
                    self.toggles += 1;
                    let ext = *self.registers.get(&mac::CTRL_EXT).unwrap_or(&0);
                    if !self.no_lpcd {
                        self.registers.insert(mac::CTRL_EXT, ext | mac::CTRL_EXT_LPCD);
                    }
                }
                self.registers.insert(register, value);
            }
            _ => {
                self.registers.insert(register, value);
            }
        }
    }

    fn pause(&mut self) {
        self.time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.time
    }
}

impl Pch {
    fn status(&self) -> u32 {
        let mut status = *self.registers.get(&reg::HSFSTS).unwrap_or(&0) & 0xFFFF;
        if !self.descriptor_invalid {
            status |= reg::FLDESVALID;
        } else {
            status &= !reg::FLDESVALID;
        }
        status
    }

    fn cycle(&mut self, status: u32) -> u32 {
        self.cycles += 1;
        let control = *self.registers.get(&reg::HSFSTS).unwrap_or(&0) >> 16;
        assert_eq!(control & reg::FLDBCOUNT_MASK, reg::FLDBCOUNT_DWORD, "four bytes at a time");
        if self.hung {
            return status & !reg::FLCDONE;
        }
        if self.failing_cycles > 0 {
            self.failing_cycles = self.failing_cycles.saturating_sub(if self.failing_cycles == u32::MAX { 0 } else { 1 });
            return status | reg::FLCDONE | reg::FLCERR;
        }
        let at = *self.registers.get(&reg::FADDR).unwrap() as usize;
        let bytes: [u8; 4] = self.flash[at..at + 4].try_into().unwrap();
        self.registers.insert(reg::FDATA0, u32::from_le_bytes(bytes));
        status | reg::FLCDONE
    }
}

/// An NVM of `kib` KiB (both banks), the image in `bank`, the other
/// bank's signature invalid; its checksum right.
fn nvm(kib: u32, bank: u32, address: [u8; 6]) -> Pch {
    let mut pch = Pch { flash: std::vec![0xFF; (kib * 1024) as usize], ..Pch::default() };
    pch.registers.insert(reg::STRAP, ((kib / 4) - 1) << 1);
    let mut words = [0u16; NVM_WORDS];
    words[0] = u16::from_le_bytes([address[0], address[1]]);
    words[1] = u16::from_le_bytes([address[2], address[3]]);
    words[2] = u16::from_le_bytes([address[4], address[5]]);
    words[0x13] = 0x8000 | 0x0123; // the signature: valid
    words[NVM_COMPAT] = NVM_COMPAT_VALID_CSUM;
    words[0x3F] = NVM_SUM.wrapping_sub(words[..0x3F].iter().fold(0u16, |s, &w| s.wrapping_add(w)));
    let base = (bank * kib * 1024 / 2) as usize;
    for (i, w) in words.iter().enumerate() {
        pch.flash[base + 2 * i..base + 2 * i + 2].copy_from_slice(&w.to_le_bytes());
    }
    // The other bank: no signature.
    let other = ((1 - bank) * kib * 1024 / 2) as usize;
    pch.flash[other + 0x26..other + 0x28].copy_from_slice(&0x0000u16.to_le_bytes());
    pch
}

const MAC: [u8; 6] = [0x00, 0x1b, 0x21, 0xaa, 0xbb, 0xcc];

#[test]
fn every_i219_is_known_by_its_number_and_nothing_else_is() {
    assert_eq!(i219(0x8086, 0x15b8), Some(("I219-V", super::Pch::Spt)));
    assert_eq!(i219(0x8086, 0x0d4e), Some(("I219-LM", super::Pch::Cnp)));
    assert_eq!(i219(0x8086, 0x0d53), Some(("I219-LM", super::Pch::Spt)), "Comet Lake's LM12 is on Linux's SPT board");
    assert_eq!(i219(0x8086, 0x550a), Some(("I219-LM", super::Pch::Mtp)));
    assert_eq!(i219(0x10ec, 0x15b8), None);
    // The legacy cards are not I219s, and no I219 is a legacy model.
    for (id, _) in crate::MODELS {
        assert_eq!(i219(0x8086, id), None);
    }
    for (id, _, _) in I219 {
        assert_eq!(crate::model(0x8086, id), None);
    }
    let mut ids: Vec<u16> = I219.iter().map(|&(id, _, _)| id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), I219.len(), "each number once");
}

#[test]
fn the_flag_is_taken_and_given_back_on_every_path() {
    let mut pch = Pch::default();
    {
        let mut flag = acquire(&mut pch).unwrap();
        assert_ne!(flag.bus().read(reg::EXTCNF_CTRL) & reg::EXTCNF_CTRL_SWFLAG, 0, "held");
    }
    assert_eq!(pch.read(reg::EXTCNF_CTRL) & reg::EXTCNF_CTRL_SWFLAG, 0, "given back when dropped");
    // An early return with it held gives it back too.
    fn early(pch: &mut Pch) -> Result<(), Refusal> {
        let _flag = acquire(pch)?;
        Err(Refusal::FlashError)
    }
    assert_eq!(early(&mut pch), Err(Refusal::FlashError));
    assert_eq!(pch.read(reg::EXTCNF_CTRL) & reg::EXTCNF_CTRL_SWFLAG, 0);
}

#[test]
fn a_flag_the_me_keeps_is_refused_in_bounded_time_never_forced() {
    let mut pch = Pch { me_holds: true, ..Pch::default() };
    assert_eq!(acquire(&mut pch).map(|_| ()), Err(Refusal::Semaphore { fwsm: 0x0000_8043 }));
    assert!(pch.time <= FLAG_FREE_WAIT + FLAG_TAKEN_WAIT + 2, "bounded: {} ticks", pch.time);
    // Set once, then cleared: never written set again.
    assert_eq!(pch.flag_writes.iter().filter(|&&w| w & reg::EXTCNF_CTRL_SWFLAG != 0).count(), 1);
    assert_eq!(pch.flag_writes.last().unwrap() & reg::EXTCNF_CTRL_SWFLAG, 0, "our half taken back");

    // Left set by someone: waited for, then refused - and not cleared,
    // since it is not ours.
    let mut pch = Pch { left_set: true, ..Pch::default() };
    assert!(matches!(acquire(&mut pch).map(|_| ()), Err(Refusal::Semaphore { .. })));
    assert!(pch.time <= FLAG_FREE_WAIT + 1);
    assert!(pch.flag_writes.is_empty(), "nothing written");
}

#[test]
fn the_nvm_is_read_from_its_valid_bank_and_its_checksum_checked() {
    for bank in [0, 1] {
        let mut pch = nvm(64, bank, MAC);
        let words = read_nvm(&mut pch).unwrap();
        assert_eq!(words[0].to_le_bytes(), [MAC[0], MAC[1]]);
        assert_eq!(words[2].to_le_bytes(), [MAC[4], MAC[5]]);
        assert_eq!(bank_words(&mut pch), 64 * 1024 / 4);
    }
    // A wrong checksum: refused, and what it adds up to said.
    let mut pch = nvm(32, 0, MAC);
    pch.flash[0x10] ^= 1;
    assert!(matches!(read_nvm(&mut pch), Err(Refusal::Checksum(sum)) if sum != NVM_SUM));
    // A wrong checksum in an image that says it never had one: the
    // "valid bit" rule, named as such (Linux would write the NVM).
    let mut pch = nvm(32, 0, MAC);
    pch.flash[2 * NVM_COMPAT] &= !1;
    assert!(matches!(read_nvm(&mut pch), Err(Refusal::ChecksumNeverMade(_))));
    assert!(std::format!("{}", read_nvm(&mut pch).unwrap_err()).contains("rule \"valid bit\""));
    // The three rules each say which they are.
    assert!(std::format!("{}", Refusal::Checksum(1)).contains("rule \"checksum\""));
    assert!(std::format!("{}", Refusal::NoValidBank).contains("rule \"no bank\""));
    // No valid bank: refused (Linux would try bank 0).
    let mut pch = nvm(32, 0, MAC);
    pch.flash[0x27] = 0x40;
    assert_eq!(read_nvm(&mut pch), Err(Refusal::NoValidBank));
}

#[test]
fn a_flash_that_fails_is_tried_again_then_refused_never_waited_for_forever() {
    // Two errors, then it works.
    let mut pch = nvm(32, 0, MAC);
    pch.failing_cycles = 2;
    assert!(read_nvm(&mut pch).is_ok());
    // Errors every time: given up after the repeats.
    let mut pch = nvm(32, 0, MAC);
    pch.failing_cycles = u32::MAX;
    assert_eq!(read_nvm(&mut pch), Err(Refusal::FlashError));
    assert_eq!(pch.cycles, FLASH_REPEAT + 1);
    // A cycle that never ends.
    let mut pch = nvm(32, 0, MAC);
    pch.hung = true;
    assert_eq!(read_nvm(&mut pch), Err(Refusal::FlashBusy));
    assert!(pch.time <= FLASH_WAIT + 2);
    // A cycle running when it came: waited for, then the read goes on.
    let mut pch = nvm(32, 0, MAC);
    pch.busy_until = 5;
    assert!(read_nvm(&mut pch).is_ok());
    // ... and one that never ends before it.
    let mut pch = nvm(32, 0, MAC);
    pch.busy_until = u64::MAX;
    assert_eq!(read_nvm(&mut pch), Err(Refusal::FlashBusy));
    // No valid descriptor.
    let mut pch = nvm(32, 0, MAC);
    pch.descriptor_invalid = true;
    assert_eq!(read_nvm(&mut pch), Err(Refusal::FlashDescriptor));
}

/// A PHY behind the MDIC register: its registers by (address, page,
/// number), the page last selected, and faults.
#[derive(Default)]
struct Mdi {
    pch: Pch,
    phy: HashMap<(u32, u32, u32), u16>,
    page: u32,
    /// Transactions that end with the error bit, before one works.
    failing: u32,
    /// Transactions never end.
    silent: bool,
    /// Every transaction ends with an error - until a LANPHYPC toggle,
    /// if `wakes_on_toggle`.
    deaf: bool,
    wakes_on_toggle: bool,
    /// Deaf until this many LANPHYPC toggles, whatever `deaf` says.
    deaf_until_toggles: u32,
    /// Answers only while the MAC forces SMBus (Some(true)), or only
    /// while it does not (Some(false)).
    only_smbus: Option<bool>,
    /// The transactions, by number, that end with an error.
    fails_at: Vec<usize>,
    transactions: Vec<(u32, u32, Option<u16>)>,
}

impl Bus for Mdi {
    fn read(&mut self, register: usize) -> u32 {
        self.pch.read(register)
    }
    fn write(&mut self, register: usize, value: u32) {
        if register != mdi::MDIC {
            return self.pch.write(register, value);
        }
        let number = (value & mdi::REG_MASK) >> mdi::REG_SHIFT;
        let addr = (value >> mdi::PHY_SHIFT) & 0x1F;
        let write = (value & mdi::OP_WRITE != 0).then_some(value as u16);
        self.transactions.push((addr, number, write));
        if self.silent {
            self.pch.registers.insert(register, value & !mdi::READY);
            return;
        }
        if self.deaf && self.wakes_on_toggle && self.pch.toggles > 0 {
            self.deaf = false;
        }
        let smbus = self.pch.registers.get(&mac::CTRL_EXT).unwrap_or(&0) & mac::CTRL_EXT_FORCE_SMBUS != 0;
        let deaf = self.deaf || self.pch.toggles < self.deaf_until_toggles || self.only_smbus.is_some_and(|only| only != smbus);
        if deaf || self.fails_at.contains(&(self.transactions.len() - 1)) {
            self.pch.registers.insert(register, value | mdi::READY | mdi::ERROR);
            return;
        }
        if self.failing > 0 {
            self.failing -= 1;
            self.pch.registers.insert(register, value | mdi::READY | mdi::ERROR);
            return;
        }
        let page = if number > mdi::MAX_MULTI_PAGE_REG { self.page } else { 0 };
        let data = match write {
            Some(data) if addr == 1 && number == mdi::PAGE_SELECT => {
                self.page = u32::from(data) >> mdi::PAGE_SHIFT;
                data
            }
            Some(data) => {
                self.phy.insert((addr, page, number), data);
                data
            }
            None => *self.phy.get(&(addr, page, number)).unwrap_or(&0xFFFF),
        };
        self.pch.registers.insert(register, (value & 0xFFFF_0000 & !mdi::OP_WRITE & !mdi::OP_READ) | mdi::READY | u32::from(data));
    }
    fn pause(&mut self) {
        self.pch.pause();
    }
    fn ticks(&mut self) -> u64 {
        self.pch.ticks()
    }
}

/// CV_SMB_CTRL, I218_ULP_CONFIG1, HV_PM_CTRL: registers step 2 uses.
const CV_SMB_CTRL: u32 = mdi::reg(769, 23);
const ULP_CONFIG1: u32 = mdi::reg(779, 16);

#[test]
fn phy_registers_are_reached_on_their_page_and_address() {
    assert_eq!((mdi::page_of(CV_SMB_CTRL), mdi::number_of(CV_SMB_CTRL)), (769, 23));
    let mut sim = Mdi::default();
    sim.phy.insert((1, 769 << 0, 23), 0x0001);
    let mut phy = Phy::new(super::Pch::Spt);
    {
        let mut flag = acquire(&mut sim).unwrap();
        assert_eq!(phy.read(&mut flag, CV_SMB_CTRL), Ok(0x0001));
        phy.write(&mut flag, ULP_CONFIG1, 0x1234).unwrap();
        // Page 0's registers are on address 2; low ones need no page.
        assert_eq!(phy.read(&mut flag, mdi::reg(0, 2)), Ok(0xFFFF), "nothing there: all ones, as an absent PHY reads");
        // The pages this driver cannot reach are refused, not tried.
        assert_eq!(phy.read(&mut flag, mdi::reg(800, 1)), Err(PhyError::Page(800)));
        assert_eq!(phy.read(&mut flag, mdi::reg(770 - 10, 17)), Err(PhyError::Page(760)));
    }
    assert_eq!(sim.phy.get(&(1, 779, 16)), Some(&0x1234));
    // The page was selected (address 1, page << 5) before each high register.
    assert_eq!(sim.transactions[0], (1, mdi::PAGE_SELECT, Some((769 << 5) as u16)));
    assert_eq!(sim.transactions[1], (1, 23, None));
    assert_eq!(sim.transactions[2], (1, mdi::PAGE_SELECT, Some((779 << 5) as u16)));
    assert_eq!(sim.transactions[4], (2, 2, None));
}

#[test]
fn failed_transactions_are_tried_again_only_where_linux_does() {
    // The SPT: no retries.
    let mut sim = Mdi { failing: 1, ..Mdi::default() };
    let mut phy = Phy::new(super::Pch::Spt);
    let mut flag = acquire(&mut sim).unwrap();
    assert_eq!(phy.read(&mut flag, mdi::reg(0, 2)), Err(PhyError::Mdi));
    drop(flag);
    // The MTP: two more tries - and none when retries are off.
    let mut sim = Mdi { failing: 2, ..Mdi::default() };
    let mut phy = Phy::new(super::Pch::Mtp);
    {
        let mut flag = acquire(&mut sim).unwrap();
        assert_eq!(phy.read(&mut flag, mdi::reg(0, 2)), Ok(0xFFFF));
    }
    assert_eq!(sim.transactions.len(), 3);
    let mut sim = Mdi { failing: 1, ..Mdi::default() };
    phy.retry_enabled = false;
    let mut flag = acquire(&mut sim).unwrap();
    assert_eq!(phy.read(&mut flag, mdi::reg(0, 2)), Err(PhyError::Mdi));
    drop(flag);
    // A PHY that never answers: bounded.
    let mut sim = Mdi { silent: true, ..Mdi::default() };
    let mut phy = Phy::new(super::Pch::Mtp);
    let mut flag = acquire(&mut sim).unwrap();
    assert_eq!(phy.read(&mut flag, mdi::reg(0, 2)), Err(PhyError::Mdi));
    drop(flag);
    assert!(sim.pch.time <= 3 * (MDI_WAIT + 1) + 2, "{} ticks", sim.pch.time);
}

/// An I219 with its NVM, a PHY that answers (its id, SMBus forced, ULP
/// configured, K1 off), LAN_INIT_DONE, and no ME.
fn lan() -> Mdi {
    let mut sim = Mdi { pch: nvm(32, 0, MAC), ..Mdi::default() };
    sim.pch.fwsm = Some(mac::FWSM_RSPCIPHY);
    sim.pch.registers.insert(mac::STATUS, mac::STATUS_LAN_INIT_DONE);
    sim.pch.registers.insert(mac::FEXTNVM7, mac::FEXTNVM7_DISABLE_SMB_PERST);
    sim.phy.insert((2, 0, 2), 0x0154);
    sim.phy.insert((2, 0, 3), 0x00A2);
    sim.phy.insert((1, 769, 23), 0x0001);
    sim.phy.insert((1, 770, 17), 0x0000);
    sim.phy.insert((1, 779, 16), 0x1FFE);
    sim
}

fn start(sim: &mut Mdi, pch: super::Pch) -> (Result<(), Refusal>, Notes) {
    let mut start = Start { bus: sim, pch, phy: Phy::new(pch), notes: Notes::default(), i217: false };
    let result = start.phy_workarounds();
    (result, start.notes)
}

fn flag_free(sim: &mut Mdi) -> bool {
    sim.read(reg::EXTCNF_CTRL) & reg::EXTCNF_CTRL_SWFLAG == 0
}

#[test]
fn without_the_me_the_phy_leaves_ulp_in_linuxs_order_and_is_reset() {
    let mut sim = lan();
    let (result, notes) = start(&mut sim, super::Pch::Cnp);
    assert_eq!(result, Ok(()));
    assert_eq!(notes, Notes { phy_id: 0x0154_00A0, ..Notes::default() });
    assert!(flag_free(&mut sim), "the flag given back");
    assert_ne!(sim.read(reg::EXTCNF_CTRL) & mac::EXTCNF_CTRL_GATE_PHY_CFG, 0, "PHY configuration gated");
    assert_eq!(sim.pch.toggles, 1, "LANPHYPC toggled once, by the ULP exit");
    assert_eq!(sim.read(mac::FEXTNVM3) & mac::FEXTNVM3_PHY_CFG_COUNTER_MASK, mac::FEXTNVM3_PHY_CFG_COUNTER_50MSEC);
    assert_eq!(sim.phy[&(1, 769, 23)] & phy_reg::CV_SMB_CTRL_FORCE_SMBUS, 0, "SMBus unforced in the PHY");
    assert_eq!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_FORCE_SMBUS, 0, "and in the MAC");
    assert_ne!(sim.phy[&(1, 770, 17)] & phy_reg::HV_PM_CTRL_K1_ENABLE, 0, "K1 back on");
    assert_eq!(sim.phy[&(1, 779, 16)], (0x1FFE & !phy_reg::ULP_CLEARED) | phy_reg::ULP_START, "ULP's configuration cleared, then committed");
    assert_eq!(sim.read(mac::FEXTNVM7) & mac::FEXTNVM7_DISABLE_SMB_PERST, 0);
    // Reset twice: after the ULP exit, and before any use of the PHY.
    assert_eq!(sim.pch.phy_resets, 2);
    // The order of the PHY's writes: SMBus, K1, ULP cleared, ULP started.
    let writes: Vec<(u32, u32)> = sim.transactions.iter().filter(|t| t.2.is_some() && t.1 != mdi::PAGE_SELECT).map(|t| (t.0, t.1)).collect();
    assert_eq!(&writes[..4], &[(1, 23), (1, 17), (1, 16), (1, 16)]);
}

#[test]
fn with_the_me_ulp_is_asked_of_it_and_waited_for_in_bounded_time() {
    let mut sim = lan();
    sim.pch.fwsm = Some(mac::FWSM_RSPCIPHY | mac::FWSM_FW_VALID);
    sim.pch.ulp_done_until = 20;
    sim.pch.registers.insert(mac::H2ME, mac::H2ME_ULP);
    let (result, notes) = start(&mut sim, super::Pch::Tgp);
    assert_eq!(result, Ok(()));
    assert!(!notes.ulp_failed && !notes.ulp_slow);
    assert_eq!(sim.read(mac::H2ME) & (mac::H2ME_ULP | mac::H2ME_ENFORCE_SETTINGS), 0, "asked with ENFORCE, which is then taken back");
    assert_eq!(sim.pch.toggles, 0, "the ME's to do: no LANPHYPC toggle");
    assert_eq!(sim.pch.phy_resets, 1);
    // An ME that never finishes: warned of, bounded, and the start goes on.
    let mut sim = lan();
    sim.pch.fwsm = Some(mac::FWSM_RSPCIPHY | mac::FWSM_FW_VALID);
    sim.pch.ulp_done_until = u64::MAX;
    let (result, notes) = start(&mut sim, super::Pch::Tgp);
    assert_eq!(result, Ok(()));
    assert!(notes.ulp_failed && notes.ulp_slow);
    assert!(sim.pch.time < 300, "{} ticks", sim.pch.time);
}

#[test]
fn a_phy_that_does_not_answer_is_power_cycled_then_refused_and_the_flag_given_back() {
    // Deaf until LANPHYPC is toggled: the ULP exit's toggle wakes it.
    let mut sim = lan();
    sim.deaf = true;
    sim.wakes_on_toggle = true;
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Ok(()));
    // Never answers: refused.
    let mut sim = lan();
    sim.deaf = true;
    let (result, notes) = start(&mut sim, super::Pch::Spt);
    assert_eq!(result, Err(Refusal::PhyUnreachable));
    assert!(notes.ulp_failed);
    assert!(flag_free(&mut sim));
    assert!(sim.pch.toggles >= 2, "toggled by the ULP exit, then again");
    // Never answers, and the ME blocks the toggle: refused, not forced.
    let mut sim = lan();
    sim.deaf = true;
    sim.pch.fwsm = Some(0);
    let toggles_before = sim.pch.toggles;
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Err(Refusal::PhyBlocked));
    assert!(flag_free(&mut sim));
    // (The ULP exit toggles before the ME's block is looked at, as
    // Linux's does; the start's own toggle is not done.)
    assert_eq!(sim.pch.toggles, toggles_before + 1);
}

#[test]
fn the_nvm_configures_the_phy_read_only_and_an_unreachable_page_refuses() {
    let mut sim = lan();
    sim.pch.registers.insert(mac::FEXTNVM, mac::FEXTNVM_SW_CONFIG_ICH8M);
    sim.pch.registers.insert(mac::EXTCNF_SIZE, 2 << 16);
    // The region at dword 0x20 (word 0x40): page 769, then register 18.
    sim.pch.registers.insert(reg::EXTCNF_CTRL, 0x20 << 16);
    let put = |sim: &mut Mdi, word: usize, value: u16| sim.pch.flash[2 * word..2 * word + 2].copy_from_slice(&value.to_le_bytes());
    put(&mut sim, 0x40, (769 << 5) as u16);
    put(&mut sim, 0x41, mdi::PAGE_SELECT as u16);
    put(&mut sim, 0x42, 0x1234);
    put(&mut sim, 0x43, 18);
    // Page 768's registers are page 0's on address 1 (Linux sets page 0 for it).
    sim.phy.insert((1, 0, 26), 0);
    sim.phy.insert((1, 0, 25), 0);
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Ok(()));
    assert_eq!(sim.phy.get(&(1, 769, 18)), Some(&0x1234));
    assert_ne!(sim.phy[&(1, 0, 26)] & phy_reg::HV_SMB_ADDR_VALID, 0, "the SMBus address set");
    assert_ne!(sim.phy[&(1, 0, 25)] & phy_reg::HV_OEM_BITS_RESTART_AN, 0, "auto-negotiation restarted");
    // A page this driver cannot reach: refused, named.
    let mut sim2 = lan();
    sim2.pch.registers.insert(mac::FEXTNVM, mac::FEXTNVM_SW_CONFIG_ICH8M);
    sim2.pch.registers.insert(mac::EXTCNF_SIZE, 2 << 16);
    sim2.pch.registers.insert(reg::EXTCNF_CTRL, 0x20 << 16);
    put(&mut sim2, 0x40, 5 << 5);
    put(&mut sim2, 0x41, mdi::PAGE_SELECT as u16);
    put(&mut sim2, 0x42, 0x1);
    put(&mut sim2, 0x43, 18);
    sim2.phy.insert((1, 0, 26), 0);
    let mut s = Start { bus: &mut sim2, pch: super::Pch::Spt, phy: Phy::new(super::Pch::Spt), notes: Notes::default(), i217: false };
    assert_eq!(s.phy_reset(), Err(Refusal::PhyPage(5)));
    assert!(flag_free(&mut sim2));
}

#[test]
fn the_mac_is_reset_with_the_flag_held_and_the_phy_too_unless_the_me_blocks_it() {
    let mut sim = lan();
    let mut s = Start { bus: &mut sim, pch: super::Pch::Adp, phy: Phy::new(super::Pch::Adp), notes: Notes::default(), i217: false };
    assert_eq!(s.reset_mac(), Ok(()));
    assert_eq!((sim.pch.global_resets, sim.pch.phy_resets), (1, 1));
    assert!(flag_free(&mut sim));
    // The flag was held when the reset was written.
    assert!(sim.pch.reset_with_flag);
    assert_eq!(sim.read(mac::RCTL), 0);
    assert_eq!(sim.read(mac::TCTL), mac::TCTL_PSP);
    assert_ne!(sim.read(mac::KABGTXD) & mac::KABGTXD_BGSQLBIAS, 0);
    // The ME blocks the PHY's reset: the MAC alone.
    let mut sim = lan();
    sim.pch.fwsm = Some(0);
    let mut s = Start { bus: &mut sim, pch: super::Pch::Adp, phy: Phy::new(super::Pch::Adp), notes: Notes::default(), i217: false };
    assert_eq!(s.reset_mac(), Ok(()));
    assert_eq!((sim.pch.global_resets, sim.pch.phy_resets), (1, 0));
    // The ME keeps the flag: no reset at all.
    let mut sim = lan();
    sim.pch.me_holds = true;
    let mut s = Start { bus: &mut sim, pch: super::Pch::Adp, phy: Phy::new(super::Pch::Adp), notes: Notes::default(), i217: false };
    assert!(matches!(s.reset_mac(), Err(Refusal::Semaphore { .. })));
    assert_eq!(sim.pch.global_resets, 0);
}

#[test]
fn the_hardware_is_set_up_as_linux_leaves_it_and_auto_negotiation_restarted() {
    let mut sim = lan();
    for (register, value) in [(0, 0x1140u16), (4, 0x01E1), (9, 0x0300), (18, 0x0200), (22, 0)] {
        sim.phy.insert((2, 0, register), value);
    }
    sim.pch.registers.insert(mac::GCR, 0x0000_003F);
    let mut s = Start { bus: &mut sim, pch: super::Pch::Tgp, phy: Phy::new(super::Pch::Tgp), notes: Notes::default(), i217: true };
    sim_address(&mut s);
    assert_eq!(sim.read(crate::reg::RAL0), 0x5634_1202);
    assert_eq!(sim.read(crate::reg::RAH0), 0x0000_BC9A | crate::reg::RAH_VALID);
    assert_eq!(sim.read(crate::reg::MTA + 4), 0);
    assert!(flag_free(&mut sim));
    // The PHY: CRS on transmit and downshift, automatic MDI-X and
    // master/slave, every speed but 1000 half with both pause bits,
    // auto-negotiation on and restarted.
    assert_eq!(sim.phy[&(2, 0, 22)], 0x8C00);
    assert_eq!(sim.phy[&(2, 0, 18)], 0x0400);
    assert_eq!(sim.phy[&(2, 0, 4)], 0x0DE1);
    assert_eq!(sim.phy[&(2, 0, 9)], 0x0200);
    assert_eq!(sim.phy[&(2, 0, 0)], 0x1140 | 0x1000 | 0x0200);
    assert_eq!(sim.phy.get(&(1, 769, 27)), Some(&0xFFFF), "the pause time in an I217-type PHY");
    // The MAC.
    assert_eq!(sim.read(mac::CTRL) & (mac::CTRL_SLU | mac::CTRL_FRCSPD | mac::CTRL_FRCDPX | mac::CTRL_MEHE), mac::CTRL_SLU | mac::CTRL_MEHE);
    assert_eq!(sim.read(mac::FCRTL), 0x5048 | mac::FCRTL_XONE);
    assert_eq!(sim.read(mac::FCRTH), 0x5C20);
    assert_eq!(sim.read(mac::FCTTV), 0xFFFF);
    assert_eq!(sim.read(mac::TXDCTL0), (1 << 22) | 0x0101_001F);
    assert_eq!(sim.read(mac::TARC1), (1 << 24) | (1 << 26) | (1 << 28) | (1 << 30));
    assert_eq!(sim.read(mac::GCR), !mac::GCR_NO_SNOOP_ALL, "Linux's value, bit for bit");
    assert_eq!(sim.read(mac::GCR) & 0x3F, 0, "no no-snoop bit: every DMA snoops the caches");
    assert_ne!(sim.read(mac::FFLT_DBG) & mac::FFLT_DBG_DONT_GATE_WAKE_DMA_CLK, 0);
    assert_ne!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_RO_DIS, 0);
    // The ME blocking the PHY: the PHY left alone, the MAC still set up.
    let mut sim = lan();
    sim.pch.fwsm = Some(0);
    let mut s = Start { bus: &mut sim, pch: super::Pch::Spt, phy: Phy::new(super::Pch::Spt), notes: Notes::default(), i217: true };
    sim_address(&mut s);
    assert!(sim.phy.get(&(1, 769, 27)).is_none());
    assert_eq!(sim.read(mac::FFLT_DBG), 0, "TGP's setting only on the TGP and later");
    assert_ne!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_RO_DIS, 0);
}

fn sim_address(s: &mut Start<'_, Mdi>) {
    assert_eq!(s.init_hw([0x02, 0x12, 0x34, 0x56, 0x9A, 0xBC]), Ok(()));
}

/// The program's side of the ring flush, simulated: hung for `hung`
/// more looks; the descriptors it was asked for.
struct SimRings {
    hung: u32,
    put: Vec<u32>,
}

impl super::Rings for SimRings {
    fn hang_state(&mut self) -> u16 {
        if self.hung > 0 {
            self.hung -= 1;
            mac::FLUSH_DESC_REQUIRED
        } else {
            0
        }
    }
    fn put_flush_descriptor(&mut self, at: u32) -> u32 {
        self.put.push(at);
        (at + 1) % 8
    }
}

#[test]
fn the_reset_flushes_a_hung_ring_first_then_resets_and_sets_up_the_card() {
    // Not hung: no descriptor, the MULR fix still turned off.
    let mut sim = lan();
    let mut rings = SimRings { hung: 0, put: Vec::new() };
    let mut s = Start { bus: &mut sim, pch: super::Pch::Cnp, phy: Phy::new(super::Pch::Cnp), notes: Notes::default(), i217: true };
    assert_eq!(s.reset(&mut rings, [2, 0, 0, 0, 0, 1]), Ok(()));
    assert!(rings.put.is_empty());
    assert_ne!(sim.read(mac::FEXTNVM11) & mac::FEXTNVM11_DISABLE_MULR_FIX, 0);
    assert_eq!(sim.read(mac::PBA), 26);
    assert_ne!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_DRV_LOAD, 0);
    assert_eq!((sim.read(mac::WUC), sim.read(mac::VET)), (0, 0x8100));
    assert_eq!(sim.pch.global_resets, 1);
    // Hung, with a ring: one descriptor at the tail, the tail moved; hung
    // still after it: the receive ring's thresholds set, receive left off.
    let mut sim = lan();
    sim.pch.registers.insert(crate::reg::TDLEN, 128);
    sim.pch.registers.insert(crate::reg::TDT, 7);
    let mut rings = SimRings { hung: 2, put: Vec::new() };
    let mut s = Start { bus: &mut sim, pch: super::Pch::Cnp, phy: Phy::new(super::Pch::Cnp), notes: Notes::default(), i217: true };
    s.flush_desc_rings(&mut rings);
    assert_eq!(rings.put, vec![7]);
    assert_eq!(sim.read(crate::reg::TDT), 0);
    assert_eq!(sim.read(mac::RXDCTL0), 0x1F | (1 << 8) | mac::RXDCTL_THRESH_UNIT_DESC);
    assert_eq!(sim.read(mac::RCTL) & crate::reg::RCTL_EN, 0);
    // Hung but no ring (TDLEN 0, as after a reset): nothing sent.
    let mut sim = lan();
    let mut rings = SimRings { hung: 2, put: Vec::new() };
    let mut s = Start { bus: &mut sim, pch: super::Pch::Cnp, phy: Phy::new(super::Pch::Cnp), notes: Notes::default(), i217: true };
    s.flush_desc_rings(&mut rings);
    assert!(rings.put.is_empty());
}

fn with_address(sim: &mut Mdi, address: [u8; 6]) {
    sim.pch.registers.insert(crate::reg::RAL0, u32::from_le_bytes([address[0], address[1], address[2], address[3]]));
    sim.pch.registers.insert(crate::reg::RAH0, u32::from(u16::from_le_bytes([address[4], address[5]])) | crate::reg::RAH_VALID);
    for (register, value) in [(0, 0x1140u16), (4, 0x01E1), (9, 0x0300), (18, 0x0200), (22, 0)] {
        sim.phy.insert((2, 0, register), value);
    }
}

#[test]
fn an_i219_starts_in_linuxs_order_with_its_nvms_address_and_its_phy_known_as_an_i217() {
    let mut sim = lan();
    with_address(&mut sim, MAC);
    let mut rings = SimRings { hung: 0, put: Vec::new() };
    let (address, notes) = super::start(&mut sim, super::Pch::Adp, &mut rings).expect("started");
    assert_eq!(address, MAC);
    assert_eq!(notes.phy_id, super::I217_E_PHY_ID);
    assert!(!notes.ulp_failed);
    // Reset twice (the probe's, then e1000e_reset's), each with the PHY.
    assert_eq!(sim.pch.global_resets, 2);
    // The I217-type PHY known by then: the pause time written into it.
    assert_eq!(sim.phy.get(&(1, 769, 27)), Some(&0xFFFF));
    assert!(flag_free(&mut sim));
    assert_eq!(sim.read(mac::VET), 0x8100);
}

#[test]
fn a_bad_nvm_refuses_a_card_left_untouched_and_a_bad_address_is_never_driven() {
    // A wrong checksum: refused before any write to the card.
    let mut sim = lan();
    with_address(&mut sim, MAC);
    sim.pch.flash[0] ^= 1;
    let mut rings = SimRings { hung: 0, put: Vec::new() };
    assert!(matches!(super::start(&mut sim, super::Pch::Adp, &mut rings), Err(Refusal::Checksum(_))));
    assert_eq!((sim.pch.global_resets, sim.pch.phy_resets, sim.pch.toggles), (0, 0, 0));
    // RAR 0 all zeros, or a group address: refused, named, not invented.
    for bad in [[0u8; 6], [0x01, 0x00, 0x5e, 0, 0, 1], [0xFF; 6]] {
        let mut sim = lan();
        with_address(&mut sim, bad);
        let mut rings = SimRings { hung: 0, put: Vec::new() };
        assert_eq!(super::start(&mut sim, super::Pch::Adp, &mut rings).map(|_| ()), Err(Refusal::Address(bad)));
        assert!(flag_free(&mut sim));
        assert!(std::format!("{}", Refusal::Address(bad)).contains("none invented"));
    }
}

/// DMA memory for the ring tests: a page-aligned buffer, and an address
/// for the card.
fn dma(memory: &mut std::vec::Vec<u8>) -> crate::Dma {
    // SAFETY: the vector outlives the Dma in each test, is used for
    // nothing else, and is big enough.
    unsafe { crate::Dma::new(memory.as_mut_ptr(), 0x1234_5000, crate::layout::NEEDED) }
}

#[test]
fn the_i219s_rings_are_the_legacy_ones_with_linuxs_tctl_and_its_own_tipg() {
    let mut memory = std::vec![0xAAu8; crate::layout::NEEDED];
    let mut sim = lan();
    sim.pch.registers.insert(crate::reg::TCTL, 0xFFF0);
    sim.pch.registers.insert(crate::reg::TIPG, 0x0060_2008);
    let ctrl = 0x0018_0241;
    sim.pch.registers.insert(mac::CTRL, ctrl);
    let mut card = super::rings(sim, dma(&mut memory), MAC).expect("rings");
    assert_eq!(card.address, MAC);
    let sim = &mut card.bus;
    assert_eq!(sim.read(crate::reg::RDBAL), 0x1234_5000);
    assert_eq!(sim.read(crate::reg::TDBAL), 0x1234_5000 + crate::layout::TX_RING as u32);
    assert_eq!(sim.read(crate::reg::RDT), (crate::RX_DESCRIPTORS - 1) as u32);
    assert_ne!(sim.read(crate::reg::RCTL) & crate::reg::RCTL_EN, 0);
    assert_eq!(sim.read(crate::reg::TIPG), 0x0060_2008, "the I219's own TIPG, as Linux leaves it");
    assert_eq!(sim.read(mac::CTRL), ctrl, "link left as init_hw set it");
    assert_eq!(sim.read(crate::reg::TCTL), crate::reg::TCTL_EN | crate::reg::TCTL_PSP | 0x0100_0000 | (15 << 4) | (63 << 12) | (0xFFF0 & !(0xFF << 4) & !(0x3FF << 12)));
    // The first receive descriptor names the first buffer; transmit is clear.
    assert_eq!(&memory[0..8], &(0x1234_5000u64 + crate::layout::RX_BUFFERS as u64).to_le_bytes());
    assert_eq!(&memory[crate::layout::TX_RING..crate::layout::TX_RING + 16], &[0; 16]);
}

#[test]
fn the_flush_descriptor_is_linuxs_and_wraps() {
    let mut memory = std::vec![0u8; crate::layout::NEEDED];
    let mut d = dma(&mut memory);
    let mut rings = super::DmaRings { dma: &mut d, hang_state: || mac::FLUSH_DESC_REQUIRED };
    assert_eq!(super::Rings::hang_state(&mut rings), mac::FLUSH_DESC_REQUIRED);
    let last = (crate::TX_DESCRIPTORS - 1) as u32;
    assert_eq!(super::Rings::put_flush_descriptor(&mut rings, last), 0);
    let at = crate::layout::TX_RING + (crate::TX_DESCRIPTORS - 1) * 16;
    assert_eq!(&memory[at..at + 8], &(0x1234_5000u64 + crate::layout::TX_RING as u64).to_le_bytes());
    assert_eq!(&memory[at + 8..at + 12], &(0x0200_0000u32 | 512).to_le_bytes());
    assert_eq!(&memory[at + 12..at + 16], &[0; 4]);
}

fn starting(sim: &mut Mdi, pch: super::Pch, i217: bool) -> Start<'_, Mdi> {
    Start { bus: sim, pch, phy: Phy::new(pch), notes: Notes::default(), i217 }
}

#[test]
fn every_refusal_says_what_and_that_the_card_is_left() {
    let refusals = [
        Refusal::Semaphore { fwsm: 0x8043 },
        Refusal::FlashDescriptor,
        Refusal::FlashBusy,
        Refusal::FlashError,
        Refusal::NoValidBank,
        Refusal::Checksum(1),
        Refusal::PhyBlocked,
        Refusal::PhyUnreachable,
        Refusal::Address([0; 6]),
        Refusal::PhyPage(5),
        Refusal::ChecksumNeverMade(1),
    ];
    let mut said: Vec<std::string::String> = refusals.iter().map(|r| std::format!("{r}")).collect();
    assert!(said.iter().all(|s| s.contains("not driven")), "{said:?}");
    assert!(said[0].contains("0x00008043") && said[9].contains("page 5"));
    said.push(std::format!("{}", Refusal::Ulp));
    said.sort();
    said.dedup();
    assert_eq!(said.len(), refusals.len() + 1, "each its own words");
}

#[test]
fn an_nvm_word_past_the_image_is_not_read() {
    let mut pch = nvm(32, 0, MAC);
    assert_eq!(nvm_word(&mut pch, 2048), Err(Refusal::FlashError));
    assert_eq!(pch.cycles, 0);
}

#[test]
fn a_phy_that_comes_back_is_found_by_the_step_that_brings_it() {
    // By SMBus: it answers only while the MAC forces it.
    let mut sim = lan();
    sim.only_smbus = Some(true);
    let (result, notes) = start(&mut sim, super::Pch::Spt);
    assert_eq!((result, notes.ulp_failed), (Ok(()), true));
    assert_eq!(sim.pch.toggles, 1, "the ULP exit's: none of the start's own");
    // By the start's own power cycle, the second - one that never says
    // it is done: waited for in bounded time.
    let mut sim = lan();
    sim.deaf_until_toggles = 2;
    sim.pch.no_lpcd = true;
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Ok(()));
    assert_eq!(sim.pch.toggles, 2);
    assert!(sim.pch.time < 300, "{} ticks", sim.pch.time);
    // By the power cycle, and out of SMBus: the MAC must follow.
    let mut sim = lan();
    sim.deaf_until_toggles = 2;
    sim.only_smbus = Some(false);
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Ok(()));
    assert_eq!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_FORCE_SMBUS, 0);
    assert!(flag_free(&mut sim));
}

#[test]
fn a_phy_is_known_by_its_whole_id() {
    let found = |sim: &mut Mdi, notes: &mut Notes| {
        let mut flag = acquire(sim).unwrap();
        Phy::new(super::Pch::Spt).accessible(&mut flag, notes)
    };
    // Half an id, and none at all.
    for missing in [3, 2] {
        let mut sim = lan();
        sim.phy.remove(&(2, 0, missing));
        let mut notes = Notes::default();
        assert!(!found(&mut sim, &mut notes));
        assert_eq!(notes.phy_id, 0);
    }
    // Another PHY than the one found before.
    let mut notes = Notes { phy_id: 0x1234_0000, ..Notes::default() };
    assert!(!found(&mut lan(), &mut notes));
    assert_eq!(notes.phy_id, 0x1234_0000);
    // Its SMBus register not read: the MAC's side is still unforced.
    let mut sim = lan();
    sim.pch.registers.insert(mac::CTRL_EXT, mac::CTRL_EXT_FORCE_SMBUS);
    sim.fails_at = vec![2, 3];
    assert!(found(&mut sim, &mut Notes::default()));
    assert_eq!(sim.phy[&(1, 769, 23)], 0x0001, "the PHY's side as it was");
    assert_eq!(sim.read(mac::CTRL_EXT) & mac::CTRL_EXT_FORCE_SMBUS, 0);
}

#[test]
fn an_me_that_blocks_the_phys_reset_is_not_an_error_until_after_one() {
    let mut sim = lan();
    sim.pch.fwsm = Some(0);
    let (result, notes) = start(&mut sim, super::Pch::Spt);
    assert_eq!((result, notes.reset_blocked, sim.pch.phy_resets), (Ok(()), true, 0));
    // Blocked once the start's reset (the second) is done: refused.
    let mut sim = lan();
    sim.pch.blocks_after = Some(2);
    assert_eq!(start(&mut sim, super::Pch::Spt).0, Err(Refusal::PhyBlocked));
    assert!(flag_free(&mut sim));
}

#[test]
fn ulp_left_without_force_neither_toggles_nor_resets() {
    let mut sim = lan();
    assert_eq!(starting(&mut sim, super::Pch::Spt, false).disable_ulp(false), Ok(()));
    assert_eq!((sim.pch.toggles, sim.pch.phy_resets), (0, 0));
    assert_eq!(sim.phy[&(1, 779, 16)], (0x1FFE & !phy_reg::ULP_CLEARED) | phy_reg::ULP_START);
    // The ME's to do: only its ULP request taken back.
    let mut sim = lan();
    sim.pch.fwsm = Some(mac::FWSM_RSPCIPHY | mac::FWSM_FW_VALID);
    sim.pch.registers.insert(mac::H2ME, mac::H2ME_ULP | mac::H2ME_ENFORCE_SETTINGS);
    assert_eq!(starting(&mut sim, super::Pch::Spt, false).disable_ulp(false), Ok(()));
    assert_eq!(sim.read(mac::H2ME), mac::H2ME_ENFORCE_SETTINGS);
    assert!(sim.transactions.is_empty(), "the PHY not touched");
}

#[test]
fn a_ring_one_descriptor_frees_is_not_flushed_further() {
    let mut sim = lan();
    sim.pch.registers.insert(crate::reg::TDLEN, 128);
    let mut rings = SimRings { hung: 1, put: Vec::new() };
    starting(&mut sim, super::Pch::Cnp, true).flush_desc_rings(&mut rings);
    assert_eq!(rings.put, vec![0]);
    assert_eq!(sim.read(mac::RXDCTL0), 0, "the receive ring left alone");
}

#[test]
fn the_phys_settings_follow_the_machines() {
    // The SMBus address and, on an I217-type PHY, its frequency.
    for (i217, freq, bits) in [(false, 3, 0), (true, 0, 0), (true, 1, 0), (true, 3, 2)] {
        let mut sim = lan();
        let strap = sim.read(reg::STRAP) & !(mac::STRAP_SMT_FREQ_MASK | mac::STRAP_SMBUS_ADDRESS_MASK);
        sim.pch.registers.insert(reg::STRAP, strap | freq << mac::STRAP_SMT_FREQ_SHIFT | 0x2A << mac::STRAP_SMBUS_ADDRESS_SHIFT);
        sim.phy.insert((1, 0, 26), 0);
        let mut phy = Phy::new(super::Pch::Spt);
        let mut flag = acquire(&mut sim).unwrap();
        Start::write_smbus_addr(&mut phy, i217, &mut flag).unwrap();
        drop(flag);
        let wanted = 0x2A | phy_reg::HV_SMB_ADDR_PEC_EN | phy_reg::HV_SMB_ADDR_VALID | ((bits & 1) << phy_reg::HV_SMB_ADDR_FREQ_LOW_SHIFT | (bits & 2) << (phy_reg::HV_SMB_ADDR_FREQ_HIGH_SHIFT - 1)) as u16;
        assert_eq!(sim.phy[&(1, 0, 26)], wanted, "i217 {i217}, frequency {freq}");
    }
    // The OEM bits: copied in D0, not otherwise; auto-negotiation not
    // restarted where the ME blocks the PHY.
    for (d0, blocked) in [(true, false), (false, false), (true, true)] {
        let mut sim = lan();
        sim.pch.registers.insert(mac::FEXTNVM, mac::FEXTNVM_SW_CONFIG_ICH8M);
        sim.pch.registers.insert(mac::PHY_CTRL, mac::PHY_CTRL_GBE_DISABLE | mac::PHY_CTRL_D0A_LPLU);
        sim.phy.insert((1, 0, 25), 0);
        sim.pch.fwsm = Some(if blocked { 0 } else { mac::FWSM_RSPCIPHY });
        assert_eq!(starting(&mut sim, super::Pch::Spt, false).oem_bits_config(d0), Ok(()));
        let mut wanted = if d0 { phy_reg::HV_OEM_BITS_GBE_DIS | phy_reg::HV_OEM_BITS_LPLU } else { 0 };
        if !blocked {
            wanted |= phy_reg::HV_OEM_BITS_RESTART_AN;
        }
        assert_eq!(sim.phy[&(1, 0, 25)], wanted);
    }
    // Software configures the PHY, says the NVM, with no region: nothing.
    let mut sim = lan();
    sim.pch.registers.insert(mac::FEXTNVM, mac::FEXTNVM_SW_CONFIG_ICH8M);
    assert_eq!(starting(&mut sim, super::Pch::Spt, false).sw_lcd_config(), Ok(()));
    assert!(sim.transactions.is_empty());
}

#[test]
fn the_hardwares_bits_and_a_phy_reset_seen_are_handled() {
    // Multiple reads in flight: TARC1's bit 28 off. No I217-type PHY: no
    // pause time written into it.
    let mut sim = lan();
    for (register, value) in [(0, 0x1140u16), (4, 0x01E1), (9, 0x0300), (18, 0x0200), (22, 0)] {
        sim.phy.insert((2, 0, register), value);
    }
    sim.pch.registers.insert(mac::TCTL, mac::TCTL_MULR);
    sim.pch.registers.insert(mac::TARC1, 1 << 28);
    sim_address(&mut starting(&mut sim, super::Pch::Spt, false));
    assert_eq!(sim.read(mac::TARC1) & (1 << 28), 0);
    assert_eq!(sim.phy.get(&(1, 769, 27)), None);
    // PHYRA (the PHY reset) is cleared by the one who saw it.
    let mut sim = lan();
    sim.pch.registers.insert(mac::STATUS, mac::STATUS_LAN_INIT_DONE | mac::STATUS_PHYRA);
    assert_eq!(starting(&mut sim, super::Pch::Spt, false).cfg_done(), Ok(()));
    assert_eq!(sim.read(mac::STATUS) & (mac::STATUS_LAN_INIT_DONE | mac::STATUS_PHYRA), 0);
    // The flag kept by the ME after the reset: an error, nothing written.
    let mut sim = lan();
    sim.pch.me_holds = true;
    assert!(matches!(starting(&mut sim, super::Pch::Spt, false).post_phy_reset(), Err(Refusal::Semaphore { .. })));
    assert!(sim.transactions.is_empty());
}

#[test]
fn rings_need_their_memory() {
    let mut memory = std::vec![0u8; crate::layout::NEEDED];
    // SAFETY: as in `dma`, with a size smaller than the buffer.
    let small = unsafe { crate::Dma::new(memory.as_mut_ptr(), 0x1234_5000, crate::layout::NEEDED - 1) };
    assert!(super::rings(lan(), small, MAC).is_err());
}

#[test]
fn the_kernels_netdebug_start_leaves_the_i219_polled() {
    // k225-rest-1: the kernel keeps an I219 for debugging over the
    // network - `start`, then `rings`, then frames sent and received by
    // polling, never an interrupt asked for.
    let mut memory = std::vec![0u8; crate::layout::NEEDED];
    let mut sim = lan();
    with_address(&mut sim, MAC);
    let mut rings = SimRings { hung: 0, put: Vec::new() };
    let (address, _) = super::start(&mut sim, super::Pch::Tgp, &mut rings).expect("started");
    assert!(flag_free(&mut sim), "the ME's flag given back before the rings");
    let mut card = super::rings(sim, dma(&mut memory), address).expect("rings");
    assert_eq!(card.address, MAC);
    assert_eq!(card.bus.pch.registers.get(&crate::reg::IMS).copied().unwrap_or(0), 0, "no interrupt unmasked");
    assert_eq!(card.bus.read(mac::IMC), 0xFFFF_FFFF, "every interrupt masked, as the reset left them");
    // Polled: a frame goes out by the tail alone.
    assert!(!card.transmit_full());
    assert!(card.send(&[0x5A; 42]));
    assert_eq!(card.bus.read(crate::reg::TDT), 1);
    assert_eq!(card.bus.pch.registers.get(&crate::reg::IMS).copied().unwrap_or(0), 0, "still none after sending");
}
