//! The driver against a simulated 82576, as QEMU 10's `igb` behaves and
//! as the datasheet says where QEMU is silent: a reset reloads RAR 0
//! from the EEPROM and leaves the link down until autonegotiation is
//! restarted (and done 50 ticks later); EECD.AUTO_RD never comes; the
//! PHY answers on address 1 only; SWSM's SMBI is taken by a read. The
//! simulation checks the rules as it goes (a queue on before its tail
//! moves, advanced descriptors only, RS only on a frame's last one) and
//! panics at the first one the driver breaks. Then hostile cards: every
//! write-back field lying, at random.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::vec::Vec;

const PHYSICAL: u64 = 0x0080_0000;
const MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];

struct State {
    registers: HashMap<usize, u32>,
    memory: Vec<u8>,
    time: u64,
    eeprom: Vec<u16>,
    phy: [u16; 32],
    /// A cable in, and something at its other end.
    cable: bool,
    autoneg_at: Option<u64>,
    /// Firmware's bits in SW_FW_SYNC (its half, 31:16), held for ever.
    firmware_holds: u32,
    smbi_stuck: bool,
    /// SMBI stuck from the next MDIC write on: the firmware sitting on
    /// SWSM while the driver holds the PHY.
    smbi_stuck_at_mdic: bool,
    /// RAR 0 loaded from the EEPROM at reset (else left empty).
    rar_from_eeprom: bool,
    link_mode: u32,
    function: u32,
    /// The card does not send: transmit descriptors stay its own.
    hold_transmit: bool,
    /// TXDCTL's enable never reads back: a transmit queue that will not
    /// switch on.
    transmit_queue_dead: bool,
    wire: Vec<Vec<u8>>,
    /// Whether each frame sent asked for its sum (TXSM), and its context's
    /// type word.
    sums: Vec<(bool, u32)>,
    context: u32,
    gathering: Vec<u8>,
    first_options: Option<u32>,
    phy_resets: u32,
    resets: u32,
    rdt_writes: u32,
    /// EIMS as the card keeps it (set by EIMS, cleared by EIMC).
    eims: u32,
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

/// QEMU's EEPROM for an 82576, its address put in and its checksum made.
const QEMU_GCR: u32 = 1 << 9 | reg::GCR_CMPL_TMOUT_RESEND | reg::GCR_CAP_VER2 | 1 << 23 | 1 << 25 | 1 << 26;
/// TCTL's reset value in QEMU's card (the datasheet's): PSP, CT, COLD,
/// and reserved bits 26 and 31:28 set.
const QEMU_TCTL: u32 = reg::TCTL_PSP | 0xF << 4 | 0x40 << 12 | 1 << 26 | 0xA << 28;

fn eeprom(mac: [u8; 6]) -> Vec<u16> {
    let mut words = std::vec![0xFFFFu16; 1024];
    for n in 0..3 {
        words[n] = u16::from_le_bytes([mac[2 * n], mac[2 * n + 1]]);
    }
    for (n, word) in words.iter_mut().enumerate().take(0x3F).skip(3) {
        *word = (n as u16).wrapping_mul(0x1111);
    }
    // No alternate address (the pointer erased, as most boards').
    words[nvm::ALT_POINTER as usize] = 0xFFFF;
    let sum = words[..0x3F].iter().fold(0u16, |s, &w| s.wrapping_add(w));
    words[0x3F] = nvm::SUM.wrapping_sub(sum);
    words
}

impl State {
    /// An MSI-X message on `vector`, as the datasheet has it: with
    /// GPIE.EIAME, the vector's bit in EIAM taken out of EIMS (QEMU's
    /// card does not do this - so only here is the driver's re-arm
    /// tested).
    fn fire(&mut self, vector: u32) {
        if self.register(reg::GPIE) & reg::GPIE_EIAME != 0 {
            self.eims &= !(self.register(reg::EIAM) & 1 << vector);
        }
    }

    fn register(&self, register: usize) -> u32 {
        self.registers.get(&register).copied().unwrap_or(0)
    }

    fn at(&mut self, physical: u64, length: usize) -> &mut [u8] {
        let start = physical.checked_sub(PHYSICAL).expect("an address below the DMA memory") as usize;
        assert!(start + length <= self.memory.len(), "an address past the DMA memory: {physical:#x}+{length}");
        &mut self.memory[start..start + length]
    }

    fn reset(&mut self) {
        self.resets += 1;
        // GCR is PCIe's, reset only with the link (Linux sets it before
        // CTRL.RST); the rest goes.
        let gcr = self.registers.get(&reg::GCR).copied();
        self.registers.clear();
        if let Some(gcr) = gcr {
            self.registers.insert(reg::GCR, gcr);
        }
        self.eims = 0;
        if self.rar_from_eeprom {
            let w = &self.eeprom;
            let (a, b, c) = (w[0].to_le_bytes(), w[1].to_le_bytes(), w[2].to_le_bytes());
            self.registers.insert(reg::ral(0), u32::from_le_bytes([a[0], a[1], b[0], b[1]]));
            self.registers.insert(reg::rah(0), u32::from(c[0]) | u32::from(c[1]) << 8 | reg::RAH_AV);
        }
        self.registers.insert(reg::CTRL_EXT, self.link_mode << 22);
        self.registers.insert(reg::TCTL, QEMU_TCTL);
        // QEMU's PHY after a reset: autonegotiation on, not complete; the
        // link down until it is restarted (igb_reset, e1000x).
        self.phy = [0; 32];
        self.phy[0] = 0x1140;
        self.phy[1] = 0x7949;
        self.phy[4] = 0x0DE1;
        self.phy[5] = 0x41E1 | 0x0200;
        self.phy[9] = 0x0F00;
        self.phy[10] = 0x3C00;
        self.autoneg_at = None;
    }

    fn link_up(&mut self) -> bool {
        if let Some(at) = self.autoneg_at {
            if self.time >= at && self.cable {
                self.phy[1] |= phy::mii::BMSR_ANEGCOMPLETE | phy::mii::BMSR_LSTATUS;
            }
        }
        self.cable && self.phy[1] & phy::mii::BMSR_ANEGCOMPLETE != 0
    }

    fn mdic(&mut self, value: u32) -> u32 {
        let address = (value >> 21) & 0x1F;
        let register = ((value >> 16) & 0x1F) as usize;
        if address != phy::ADDRESS {
            return self.register(reg::MDIC) | e1000::pch::mdi::ERROR | e1000::pch::mdi::READY;
        }
        if value & e1000::pch::mdi::OP_READ != 0 {
            self.link_up();
            return (value & !0xFFFF) | u32::from(self.phy[register]) | e1000::pch::mdi::READY;
        }
        let data = value as u16;
        if register == 0 {
            self.phy[0] = data & !(0x8000 | 0x0200);
            if data & 0x0200 != 0 && data & 0x1000 != 0 {
                self.phy[1] &= !(phy::mii::BMSR_ANEGCOMPLETE | phy::mii::BMSR_LSTATUS);
                self.autoneg_at = Some(self.time + 50);
            }
        } else {
            self.phy[register] = data;
        }
        value | e1000::pch::mdi::READY
    }

    fn transmit(&mut self) {
        if self.hold_transmit || self.register(reg::TXDCTL) & reg::XDCTL_ENABLE == 0 || self.register(reg::TCTL) & reg::TCTL_EN == 0 {
            return;
        }
        let base = u64::from(self.register(reg::TDBAL)) | u64::from(self.register(reg::TDBAH)) << 32;
        let count = self.register(reg::TDLEN) as usize / desc::SIZE;
        let mut head = self.register(reg::TDH) as usize;
        let tail = self.register(reg::TDT) as usize;
        assert!(tail < count, "TDT past the ring");
        while head != tail {
            let at = base + (head * desc::SIZE) as u64;
            let d: [u8; 16] = self.at(at, 16).try_into().unwrap();
            let command = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let options = u32::from_le_bytes(d[12..16].try_into().unwrap());
            assert!(command & desc::TX_DEXT != 0, "a legacy transmit descriptor");
            let kind = command & (0xF << 20);
            if kind == desc::TX_DTYP_CONTEXT {
                assert!(command & desc::TX_RS == 0, "RS on a context descriptor");
                self.context = command;
            } else {
                assert_eq!(kind, desc::TX_DTYP_DATA, "an unknown descriptor type");
                let length = (command & 0xFFFF) as usize;
                let buffer = u64::from_le_bytes(d[0..8].try_into().unwrap());
                let bytes = self.at(buffer, length).to_vec();
                self.gathering.extend_from_slice(&bytes);
                self.first_options.get_or_insert(options);
                let end = command & desc::TX_EOP != 0;
                assert!(command & desc::TX_RS == 0 || end, "RS before a frame's last descriptor");
                if end {
                    let frame = std::mem::take(&mut self.gathering);
                    let options = self.first_options.take().unwrap();
                    assert_eq!((options >> desc::TX_PAYLEN_SHIFT) as usize, frame.len(), "PAYLEN is not the frame's length");
                    self.sums.push((options & desc::TX_POPTS_TXSM != 0, self.context));
                    self.wire.push(frame);
                }
                if command & desc::TX_RS != 0 {
                    // The write-back: reserved, then DD.
                    let wb = self.at(at, 16);
                    wb.fill(0);
                    wb[12] = 1;
                }
            }
            head = (head + 1) % count;
        }
        self.registers.insert(reg::TDH, head as u32);
    }

    /// A frame from the wire into the next free receive descriptor, with
    /// these status bits (DD and EOP added); false if none was free.
    fn arrive(&mut self, frame: &[u8], status: u32) -> bool {
        let base = u64::from(self.register(reg::RDBAL)) | u64::from(self.register(reg::RDBAH)) << 32;
        let count = self.register(reg::RDLEN) as usize / desc::SIZE;
        let head = self.register(reg::RDH) as usize;
        if self.register(reg::RXDCTL) & reg::XDCTL_ENABLE == 0 || head == self.register(reg::RDT) as usize {
            return false;
        }
        let at = base + (head * desc::SIZE) as u64;
        let buffer = u64::from_le_bytes(self.at(at, 8).try_into().unwrap());
        assert_eq!(u64::from_le_bytes(self.at(at + 8, 8).try_into().unwrap()), 0, "a header address (or DD) left in a descriptor given to the card");
        self.at(buffer, frame.len()).copy_from_slice(frame);
        let wb = self.at(at, 16);
        // The write-back overwrites the address: junk there.
        wb[0..8].copy_from_slice(&0xDEAD_BEEF_0BAD_F00Du64.to_le_bytes());
        wb[8..12].copy_from_slice(&(status | desc::RX_DD | desc::RX_EOP).to_le_bytes());
        wb[12..14].copy_from_slice(&(frame.len() as u16).to_le_bytes());
        wb[14..16].fill(0);
        self.registers.insert(reg::RDH, ((head + 1) % count) as u32);
        true
    }

    /// Any 16 bytes into receive slot `slot`: a card that lies.
    fn scribble(&mut self, slot: usize, bytes: [u8; 16]) {
        let base = u64::from(self.register(reg::RDBAL));
        self.at(base + (slot * 16) as u64, 16).copy_from_slice(&bytes);
    }
}

impl Bus for Sim {
    fn read(&mut self, register: usize) -> u32 {
        let mut s = self.0.borrow_mut();
        assert!(register + 4 <= reg::NEEDED, "a register past the ones used: {register:#x}");
        match register {
            reg::TXDCTL if s.transmit_queue_dead => s.register(reg::TXDCTL) & !reg::XDCTL_ENABLE,
            reg::ICR => s.registers.insert(reg::ICR, 0).unwrap_or(0),
            reg::SWSM => {
                let value = s.register(reg::SWSM);
                if s.smbi_stuck {
                    return value | reg::SWSM_SMBI;
                }
                s.registers.insert(reg::SWSM, value | reg::SWSM_SMBI);
                value
            }
            reg::SW_FW_SYNC => s.register(reg::SW_FW_SYNC) | s.firmware_holds << 16,
            reg::STATUS => {
                let up = s.link_up();
                let master = s.register(reg::CTRL) & reg::CTRL_GIO_MASTER_DISABLE == 0;
                let function = s.function << reg::STATUS_FUNC_SHIFT;
                function | if up { reg::STATUS_LU | reg::STATUS_FD | 2 << reg::STATUS_SPEED_SHIFT } else { 0 } | if master { reg::STATUS_GIO_MASTER_ENABLE } else { 0 }
            }
            reg::EIMS => s.eims,
            _ => s.register(register),
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        assert!(register + 4 <= reg::NEEDED, "a register past the ones used: {register:#x}");
        match register {
            reg::CTRL => {
                if value & reg::CTRL_RST != 0 {
                    s.reset();
                    return;
                }
                if value & reg::CTRL_PHY_RST != 0 {
                    s.phy_resets += 1;
                }
                s.registers.insert(reg::CTRL, value);
            }
            reg::EERD => {
                if value & reg::EERD_START != 0 {
                    let address = (value >> reg::EERD_ADDR_SHIFT) & reg::EERD_ADDR_MASK;
                    let data = u32::from(s.eeprom.get(address as usize).copied().unwrap_or(0));
                    s.registers.insert(reg::EERD, reg::EERD_DONE | address << reg::EERD_ADDR_SHIFT | data << reg::EERD_DATA_SHIFT);
                }
            }
            reg::MDIC => {
                if s.smbi_stuck_at_mdic {
                    s.smbi_stuck = true;
                }
                let answer = s.mdic(value);
                s.registers.insert(reg::MDIC, answer);
            }
            reg::RDT => {
                assert!(s.register(reg::RXDCTL) & reg::XDCTL_ENABLE != 0 || value == 0, "RDT moved before the receive queue was on");
                s.rdt_writes += 1;
                s.registers.insert(reg::RDT, value);
            }
            reg::TDT => {
                assert!(s.register(reg::TXDCTL) & reg::XDCTL_ENABLE != 0 || value == 0, "TDT moved before the transmit queue was on");
                s.registers.insert(reg::TDT, value);
                s.transmit();
            }
            reg::EIMS => s.eims |= value,
            reg::EIMC => s.eims &= !value,
            _ => {
                s.registers.insert(register, value);
            }
        }
    }

    fn pause(&mut self) {
        self.0.borrow_mut().time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
}

fn sim() -> Sim {
    Sim(Rc::new(RefCell::new(State {
        // GCR as QEMU's card has it (L0S_ADJUST, RESEND, CAP_VER2, the
        // L1 latency bits): a version 2 capability.
        registers: HashMap::from([(reg::GCR, QEMU_GCR)]),
        memory: std::vec![0u8; layout::NEEDED],
        time: 0,
        eeprom: eeprom(MAC),
        phy: [0; 32],
        cable: true,
        autoneg_at: None,
        firmware_holds: 0,
        smbi_stuck: false,
        smbi_stuck_at_mdic: false,
        rar_from_eeprom: true,
        link_mode: 0,
        function: 0,
        transmit_queue_dead: false,
        hold_transmit: false,
        wire: Vec::new(),
        sums: Vec::new(),
        context: 0,
        gathering: Vec::new(),
        first_options: None,
        phy_resets: 0,
        resets: 0,
        rdt_writes: 0,
        eims: 0,
    })))
}

fn dma(sim: &Sim) -> Dma {
    let base = sim.0.borrow_mut().memory.as_mut_ptr();
    // SAFETY: the simulation's memory, as big as the layout, lives as
    // long as the test; only the card and the simulation use it.
    unsafe { Dma::new(base, PHYSICAL, layout::NEEDED) }
}

fn start(sim: &Sim, mac: Mac) -> Result<Card<Sim>, Refusal> {
    // Reset first, as the card comes out of power-on.
    sim.0.borrow_mut().reset();
    Card::start(sim.clone(), dma(sim), mac)
}

fn card(sim: &Sim) -> Card<Sim> {
    start(sim, Mac::I82576).expect("the card should start")
}

/// An IPv4 UDP frame of `length` bytes to us.
fn frame(length: usize, fill: u8) -> Vec<u8> {
    let mut f = std::vec![fill; length];
    f[0..6].copy_from_slice(&MAC);
    f[6..12].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
    f[12..14].copy_from_slice(&[0x08, 0x00]);
    f
}

#[test]
fn the_tested_ids_are_the_driven_ones() {
    let tested: Vec<u16> = MODELS.iter().filter(|m| m.tested).map(|m| m.device).collect();
    assert_eq!(tested, DRIVEN.to_vec());
    assert!(driven(VENDOR, 0x10C9).is_some());
    assert!(model(VENDOR, 0x1533).is_some() && driven(VENDOR, 0x1533).is_none(), "the I210 listed, not driven");
    assert!(model(0x10EC, 0x10C9).is_none());
    let mut ids: Vec<u16> = MODELS.iter().map(|m| m.device).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), MODELS.len(), "an id listed twice");
}

#[test]
fn starts_as_qemus_82576() {
    let sim = sim();
    let mut card = card(&sim);
    assert_eq!(card.address, MAC);
    assert_eq!(card.address_from, AddressFrom { invm: false, nvm: Some(MAC), written: false, alternate: false });
    assert!(card.phy_reset);
    let s = sim.0.borrow();
    // The link's MAC bits: SLU, nothing forced, no pause frames.
    let ctrl = s.register(reg::CTRL);
    assert_eq!(ctrl & (reg::CTRL_SLU | reg::CTRL_FRCSPD | reg::CTRL_FRCDPX | reg::CTRL_RFCE | reg::CTRL_TFCE | reg::CTRL_VME), reg::CTRL_SLU);
    // The 82576's PCIe completions: a version 2 capability's timeout is
    // not GCR's, so only RESEND cleared.
    assert_eq!(s.register(reg::GCR), QEMU_GCR & !reg::GCR_CMPL_TMOUT_RESEND);
    // TCTL: its own fields set, the reserved bits kept.
    assert_eq!(s.register(reg::TCTL), reg::TCTL_EN | reg::TCTL_PSP | reg::TCTL_CT | reg::TCTL_COLD | reg::TCTL_RTLC | 1 << 26 | 0xA << 28);
    // Every receive address but the first cleared - 24 on an 82576.
    assert_eq!((1..24).filter(|&n| s.registers.contains_key(&reg::rah(n))).count(), 23);
    assert_eq!(reg::rah(23), 0x54E0 + 7 * 8 + 4);
    let rctl = s.register(reg::RCTL);
    assert_eq!(rctl, reg::RCTL_EN | reg::RCTL_BAM | reg::RCTL_SECRC, "promiscuous, long frames, the VLAN filter: all off");
    assert_eq!(rctl & (reg::RCTL_UPE | reg::RCTL_MPE | reg::RCTL_LPE | reg::RCTL_SBP | reg::RCTL_VFE), 0);
    assert_eq!(s.register(reg::SRRCTL), 2 | reg::SRRCTL_DESCTYPE_ADV_ONEBUF);
    assert_eq!(s.register(reg::RDT), (RX_DESCRIPTORS - 1) as u32);
    assert_eq!(s.register(reg::RDLEN), 4096);
    assert_eq!(s.register(reg::RDBAL), PHYSICAL as u32);
    assert_eq!(s.register(reg::TDBAL), (PHYSICAL + 0x1000) as u32);
    assert!(s.register(reg::CTRL_EXT) & reg::CTRL_EXT_DRV_LOAD != 0, "the firmware told a driver has the card");
    let control = s.register(reg::CTRL);
    assert!(control & reg::CTRL_SLU != 0 && control & (reg::CTRL_FRCSPD | reg::CTRL_FRCDPX | reg::CTRL_LRST | reg::CTRL_GIO_MASTER_DISABLE) == 0);
    // Autonegotiation: 10/100 and 1000 full, no pause; restarted.
    assert_eq!(s.phy[4] & 0x0DE0, phy::mii::ADVERTISED);
    assert_eq!(s.phy[9] & 0x0300, phy::mii::ADVERTISE_1000FULL);
    assert!(s.autoneg_at.is_some());
    assert_eq!(s.register(reg::SW_FW_SYNC), 0, "every semaphore bit given back");
    assert_eq!(s.register(reg::SWSM) & (reg::SWSM_SMBI | reg::SWSM_SWESMBI), 0);
    assert_eq!(s.resets, 2, "reset by the driver");
    assert_eq!(s.phy_resets, 1);
    drop(s);
    // The link comes 50 ticks after the restart, not before.
    assert!(!card.link().up);
    assert!(card.wait_for_link(LINK_WAIT));
    assert_eq!(card.link(), Link { up: true, speed: 1000, full: true });
    assert_eq!(card.negotiation(), Ok(phy::Negotiation::Resolved { speed: 1000, full: true }));
}

#[test]
fn refuses_a_wrong_checksum_and_says_the_sum() {
    let sim = sim();
    let word = sim.0.borrow().eeprom[5];
    sim.0.borrow_mut().eeprom[5] = word.wrapping_add(0x0100);
    match start(&sim, Mac::I82576) {
        Err(Refusal::Checksum(sum, 0)) => assert_eq!(sum, nvm::SUM.wrapping_add(0x0100)),
        other => panic!("{:?}", other.err()),
    }
    assert_eq!(sim.0.borrow().register(reg::SW_FW_SYNC), 0, "the NVM's bit given back on the refusal too");
}

#[test]
fn refuses_serdes_and_sgmii() {
    for mode in 1..=3 {
        let sim = sim();
        sim.0.borrow_mut().link_mode = mode;
        assert_eq!(start(&sim, Mac::I82576).err(), Some(Refusal::NotCopper(mode)));
    }
}

#[test]
fn never_forces_the_firmwares_semaphore() {
    let sim = sim();
    sim.0.borrow_mut().firmware_holds = reg::swfw_phy(0);
    assert_eq!(start(&sim, Mac::I82576).err(), Some(Refusal::Phy(phy::PhyError::Busy(phy::Busy::Held(reg::swfw_phy(0) << 16)))));
    assert_eq!(sim.0.borrow().register(reg::SW_FW_SYNC) & 0xFFFF, 0, "nothing of ours left held");
    let sim = self::sim();
    sim.0.borrow_mut().firmware_holds = reg::SWFW_EEP;
    assert!(matches!(start(&sim, Mac::I82576).err(), Some(Refusal::NvmBusy(phy::Busy::Held(_)))));
    let sim = self::sim();
    sim.0.borrow_mut().smbi_stuck = true;
    assert_eq!(start(&sim, Mac::I82576).err(), Some(Refusal::NvmBusy(phy::Busy::Smbi)));
    // A bounded wait: a second at most for the bit, not for ever.
    assert!(sim.0.borrow().time < 400);
}

#[test]
fn the_semaphore_given_back_never_forced_and_quick_looks() {
    let sim = sim();
    let mut card = card(&sim);
    let mask = reg::swfw_phy(0);
    // The firmware holds the PHY: a look while serving tries once and
    // gives up - a tick or so, not SYNC_TRIES pauses.
    sim.0.borrow_mut().firmware_holds = mask;
    let before = sim.0.borrow().time;
    let got = card.negotiation();
    assert_eq!(got, Err(phy::PhyError::Busy(phy::Busy::Held(mask << 16))));
    assert!(sim.0.borrow().time - before <= 2 * phy::SWSM_WAIT + 2, "one try");
    assert!(std::format!("{}", phy::Busy::Held(mask << 16)).starts_with("the firmware holds it"));
    sim.0.borrow_mut().firmware_holds = 0;
    // The firmware takes SWSM while we hold the PHY and never lets it
    // go: our bit is left set, not cleared without SWSM.
    sim.0.borrow_mut().smbi_stuck_at_mdic = true;
    let before = sim.0.borrow().time;
    assert!(card.negotiation().is_ok(), "the reads themselves were done");
    assert!(sim.0.borrow().time - before <= 2 * phy::SWSM_WAIT + 2, "a quick look gives back quickly too");
    assert_eq!(sim.0.borrow().register(reg::SW_FW_SYNC) & mask, mask, "left set: not forced");
    // SWSM free again: the bit says whose it is.
    {
        let mut s = sim.0.borrow_mut();
        s.smbi_stuck_at_mdic = false;
        s.smbi_stuck = false;
        s.registers.insert(reg::SWSM, 0);
    }
    let busy = card.negotiation().unwrap_err();
    assert_eq!(busy, phy::PhyError::Busy(phy::Busy::Held(mask)));
    let phy::PhyError::Busy(busy) = busy else { unreachable!() };
    assert!(std::format!("{busy}").starts_with("a driver before this one left its bit set"));
}

#[test]
fn the_nvms_address_when_rar0_has_none() {
    let sim = sim();
    sim.0.borrow_mut().rar_from_eeprom = false;
    let card = card(&sim);
    assert_eq!(card.address, MAC);
    assert!(card.address_from.written);
    assert_eq!(sim.0.borrow().register(reg::rah(0)) & reg::RAH_AV, reg::RAH_AV);
    // Neither: refused. A group address in the NVM is not one.
    let sim = self::sim();
    {
        let mut s = sim.0.borrow_mut();
        s.rar_from_eeprom = false;
        s.eeprom = eeprom([0x01, 0, 0x5E, 0, 0, 0xFB]);
    }
    assert_eq!(start(&sim, Mac::I82576).err(), Some(Refusal::NoAddress));
}

#[test]
fn an_82576s_alternate_address() {
    const ALTERNATE: [u8; 6] = [0x02, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE];
    let with = |address: [u8; 6], pointer: u16| {
        let sim = sim();
        {
            let mut s = sim.0.borrow_mut();
            let mut words = eeprom(MAC);
            words[usize::from(nvm::ALT_POINTER)] = pointer;
            let sum = words[..0x3F].iter().fold(0u16, |s, &w| s.wrapping_add(w));
            words[0x3F] = nvm::SUM.wrapping_sub(sum);
            // (Pointer 0 is "none": nothing written where it points.)
            for n in (0..3).filter(|_| pointer != 0) {
                if let Some(word) = words.get_mut(usize::from(pointer) + n) {
                    *word = u16::from_le_bytes([address[2 * n], address[2 * n + 1]]);
                }
            }
            s.eeprom = words;
        }
        let card = card(&sim);
        (card.address, card.address_from.alternate, sim)
    };
    let (address, alternate, sim) = with(ALTERNATE, 0x100);
    assert_eq!((address, alternate), (ALTERNATE, true));
    let s = sim.0.borrow();
    assert_eq!(s.register(reg::rah(0)) & reg::RAH_AV, reg::RAH_AV, "written to RAR 0, as Linux");
    assert_eq!(s.register(reg::ral(0)), u32::from_le_bytes([0x02, 0xAA, 0xBB, 0xCC]));
    drop(s);
    // A group's address there is ignored, as Linux; a pointer past the
    // NVM, or none, too.
    assert_eq!(with([0x03, 0, 0, 0, 0, 1], 0x100).0, MAC);
    assert_eq!(with(ALTERNATE, 0x3FFE).0, MAC);
    assert_eq!(with(ALTERNATE, 0).0, MAC);
    // QEMU's: a pointer (0xE0) to three zero words - not an address.
    let (address, alternate, _) = with([0; 6], 0xE0);
    assert_eq!((address, alternate), (MAC, false));
    assert_eq!(nvm::alternate_at(0x100, 1), Some(0x103));
    assert_eq!(nvm::alternate_at(0xFFFF, 0), None);
    assert_eq!(nvm::alternate_at(0x3FFD, 0), Some(0x3FFD));
    assert_eq!(nvm::alternate_at(0x3FFE, 0), None);
}

#[test]
fn a_version_1_pcie_capability_gets_its_timeout_in_gcr() {
    let sim = sim();
    sim.0.borrow_mut().registers.insert(reg::GCR, reg::GCR_CMPL_TMOUT_RESEND);
    let _card = card(&sim);
    assert_eq!(sim.0.borrow().register(reg::GCR), reg::GCR_CMPL_TMOUT_10MS);
    // Not the 82576: left as found (Linux's other resets do not).
    let sim = self::sim();
    let _ = start(&sim, Mac::I350);
    assert_eq!(sim.0.borrow().register(reg::GCR), QEMU_GCR);
}

#[test]
fn a_queue_that_will_not_start_leaves_the_card_quiet() {
    let sim = sim();
    sim.0.borrow_mut().transmit_queue_dead = true;
    assert_eq!(start(&sim, Mac::I82576).err(), Some(Refusal::Queue("transmit")));
    let s = sim.0.borrow();
    // The receive ring was live already: quiet again, and the firmware
    // not told a driver has the card.
    assert_eq!(s.register(reg::RCTL) & reg::RCTL_EN, 0);
    assert_eq!(s.register(reg::RXDCTL), 0);
    assert_eq!(s.register(reg::IMC), u32::MAX);
    assert_eq!(s.register(reg::CTRL_EXT) & reg::CTRL_EXT_DRV_LOAD, 0);
}

#[test]
fn the_nvm_by_itself() {
    let words = eeprom(MAC);
    let section: [u16; 64] = words[..64].try_into().unwrap();
    assert_eq!(nvm::checksum(&section), nvm::SUM);
    assert_eq!(nvm::address([words[0], words[1], words[2]], Mac::I82576, 0), MAC);
    let mut second = MAC;
    second[5] ^= 1;
    assert_eq!(nvm::address([words[0], words[1], words[2]], Mac::I82576, 1), second, "an 82576's second port");
    assert_eq!(nvm::address([words[0], words[1], words[2]], Mac::I350, 1), MAC, "an I350's port has its own section");
    assert_eq!((nvm::section(Mac::I350, 0), nvm::section(Mac::I350, 1), nvm::section(Mac::I82580, 2), nvm::section(Mac::I350, 3)), (0, 0x80, 0xC0, 0x100));
    assert_eq!(nvm::section(Mac::I82576, 1), 0);
    assert!(!nvm::usable([0; 6]) && !nvm::usable([0xFF; 6]) && !nvm::usable([1, 2, 3, 4, 5, 6]) && nvm::usable(MAC));
}

#[test]
fn the_invm_records() {
    let word = |address: u32, data: u16| nvm::INVM_WORD | address << 9 | u32::from(data) << 16;
    let mut invm = [0u32; reg::INVM_WORDS];
    invm[0] = nvm::INVM_CSR;
    invm[1] = word(0, 0xBAD0); // the CSR's data word: skipped, not a record
    invm[2] = nvm::INVM_RSA;
    invm[3..11].fill(word(0, 0xBAD1)); // the key's eight: skipped
    invm[11] = nvm::INVM_PHY;
    invm[12] = word(0, 0x5452);
    invm[13] = word(1, 0x1200);
    invm[14] = word(0, 0x9999); // a later one for word 0: the first wins
    invm[15] = word(2, 0x5634);
    assert_eq!(nvm::invm_word(&invm, 0), Ok(0x5452));
    assert_eq!(nvm::invm_word(&invm, 1), Ok(0x1200));
    assert_eq!(nvm::invm_word(&invm, 2), Ok(0x5634));
    assert_eq!(nvm::invm_word(&invm, 3), Err(nvm::Error::NoRecord));
    // The end: nothing after it is read.
    invm[13] = nvm::INVM_END;
    assert_eq!(nvm::invm_word(&invm, 1), Err(nvm::Error::NoRecord));
    // A key at the very end, whose eight words would run past: the walk
    // ends at the 64th word whatever it says.
    let mut lying = [nvm::INVM_RSA; reg::INVM_WORDS];
    lying[63] = nvm::INVM_RSA;
    assert_eq!(nvm::invm_word(&lying, 0), Err(nvm::Error::NoRecord));
    let all = [word(5, 1); reg::INVM_WORDS];
    assert_eq!(nvm::invm_word(&all, 6), Err(nvm::Error::NoRecord));
}

/// A Bus that answers the iNVM's words from a list: the simulation's
/// reset clears its registers, and an iNVM is not a register a reset
/// clears.
struct Invm(Sim, [u32; reg::INVM_WORDS]);

impl Bus for Invm {
    fn read(&mut self, register: usize) -> u32 {
        match (0..reg::INVM_WORDS).find(|&n| reg::invm_data(n) == register) {
            Some(n) => self.1[n],
            None => self.0.read(register),
        }
    }
    fn write(&mut self, register: usize, value: u32) {
        self.0.write(register, value)
    }
    fn pause(&mut self) {
        self.0.pause()
    }
    fn ticks(&mut self) -> u64 {
        self.0.ticks()
    }
}

#[test]
fn a_flashless_i210s_address_from_its_invm() {
    let sim = sim();
    {
        let mut s = sim.0.borrow_mut();
        s.rar_from_eeprom = false;
        // No EEPROM at all: a wrong sum, were it read.
        s.eeprom = std::vec![0; 1024];
        s.reset();
    }
    let mut records = [0u32; reg::INVM_WORDS];
    records[0] = nvm::INVM_CSR;
    records[1] = 0xFFFF_FFFF;
    records[2] = 0x01 | 0x5452 << 16;
    records[3] = 0x01 | 1 << 9 | 0x1200 << 16;
    records[4] = 0x01 | 2 << 9 | 0x5634 << 16;
    let card = Card::start(Invm(sim.clone(), records), dma(&sim), Mac::I210).expect("the I210 should start from its iNVM");
    assert_eq!(card.address, MAC);
    assert_eq!(card.address_from, AddressFrom { invm: true, nvm: Some(MAC), written: true, alternate: false });
    // With a flash (EECD says so) the same card reads its EEPROM: here
    // all zeroes, so its checksum is wrong.
    let sim = self::sim();
    sim.0.borrow_mut().reset();
    struct Flash(Sim);
    impl Bus for Flash {
        fn read(&mut self, register: usize) -> u32 {
            let value = self.0.read(register);
            if register == reg::EECD { value | reg::EECD_FLASH_DETECTED_I210 } else { value }
        }
        fn write(&mut self, register: usize, value: u32) {
            self.0.write(register, value)
        }
        fn pause(&mut self) {
            self.0.pause()
        }
        fn ticks(&mut self) -> u64 {
            self.0.ticks()
        }
    }
    sim.0.borrow_mut().eeprom[9] = 1;
    assert!(matches!(Card::start(Flash(sim.clone()), dma(&sim), Mac::I210).err(), Some(Refusal::Checksum(_, 0))));
}

#[test]
fn negotiation_states() {
    use phy::{mii, Negotiation, Registers};
    let done = Registers { control: mii::BMCR_ANENABLE, status: mii::BMSR_ANEGCOMPLETE | mii::BMSR_LSTATUS, advertise: mii::ADVERTISED, partner: mii::ADVERTISED, gigabit: mii::ADVERTISE_1000FULL, gigabit_partner: mii::LPA_1000FULL | mii::LPA_1000HALF };
    assert_eq!(Negotiation::read(done), Negotiation::Resolved { speed: 1000, full: true });
    assert!(Negotiation::link(done));
    assert_eq!(Negotiation::read(Registers { gigabit_partner: mii::LPA_1000HALF, ..done }), Negotiation::Resolved { speed: 100, full: true }, "1000 half is not ours");
    assert_eq!(Negotiation::read(Registers { gigabit_partner: 0, partner: mii::ADVERTISE_100HALF | mii::ADVERTISE_10FULL, ..done }), Negotiation::Resolved { speed: 100, full: false });
    assert_eq!(Negotiation::read(Registers { gigabit_partner: 0, partner: mii::ADVERTISE_10HALF, ..done }), Negotiation::Resolved { speed: 10, full: false });
    assert_eq!(Negotiation::read(Registers { gigabit_partner: 0, partner: 0, ..done }), Negotiation::NoCommonMode);
    assert_eq!(Negotiation::read(Registers { status: 0, ..done }), Negotiation::Negotiating);
    assert!(!Negotiation::link(Registers { status: mii::BMSR_ANEGCOMPLETE, ..done }));
    assert_eq!(Negotiation::read(Registers { status: mii::BMSR_RFAULT | mii::BMSR_ANEGCOMPLETE, ..done }), Negotiation::Fault);
    assert_eq!(Negotiation::read(Registers { control: 0, ..done }), Negotiation::Disabled);
}

#[test]
fn receives_frames_and_rewrites_each_descriptor() {
    let sim = sim();
    let mut card = card(&sim);
    let sums = desc::RX_IPCS | desc::RX_L4I;
    let frames = [(frame(60, 1), sums), (frame(1514, 2), sums | desc::RX_ERR_L4E), (frame(100, 3), 0), (frame(80, 4), sums | desc::RX_IXSM)];
    for (f, status) in &frames {
        assert!(sim.0.borrow_mut().arrive(f, *status));
    }
    let mut got = Vec::new();
    assert_eq!(card.receive(|f, checked| got.push((f.map(<[u8]>::to_vec), checked))), 4);
    let expect: Vec<_> = frames.iter().zip([true, false, false, false]).map(|((f, _), checked)| (Some(f.clone()), checked)).collect();
    assert_eq!(got, expect, "a wrong L4 sum, no sums, IXSM: passed on, unchecked");
    // Given back whole: the simulation's write-back junk replaced by the
    // buffer's address (arrive checks the header address is 0).
    for n in 0..4 {
        let d = card.dma.descriptor(layout::RX_RING + n * 16);
        assert_eq!(u64::from_le_bytes(d[0..8].try_into().unwrap()), PHYSICAL + (layout::RX_BUFFERS + n * BUFFER) as u64);
        assert_eq!(&d[8..16], &[0; 8]);
    }
    // RDT once RX_TELL_AFTER were given back, not before.
    let writes = sim.0.borrow().rdt_writes;
    for n in 0..RX_TELL_AFTER {
        assert!(sim.0.borrow_mut().arrive(&frame(64, n as u8), 0));
    }
    card.receive(|_, _| {});
    assert_eq!(sim.0.borrow().rdt_writes, writes + 1);
    assert_eq!(sim.0.borrow().register(reg::RDT) as usize, RX_TELL_AFTER + 4 - 1);
}

#[test]
fn a_write_back_that_lies_is_a_lost_frame() {
    let sim = sim();
    let mut card = card(&sim);
    let lie = |status: u32, length: u16| {
        let mut d = [0xA5u8; 16];
        d[8..12].copy_from_slice(&status.to_le_bytes());
        d[12..14].copy_from_slice(&length.to_le_bytes());
        d
    };
    let dd = desc::RX_DD | desc::RX_EOP;
    let cases = [lie(dd, 0), lie(dd, 13), lie(dd, BUFFER as u16 + 1), lie(dd, u16::MAX), lie(dd | desc::RX_ERR_CE, 60), lie(dd | desc::RX_ERR_RXE, 60)];
    for (slot, d) in cases.iter().enumerate() {
        sim.0.borrow_mut().scribble(slot, *d);
    }
    let mut got = Vec::new();
    assert_eq!(card.receive(|f, c| got.push((f.map(<[u8]>::len), c))), cases.len());
    assert_eq!(got, std::vec![(None, false); 6]);
    assert_eq!(card.lies, 4, "four impossible lengths counted; two damaged frames are not lies");
    // The longest honest frame, exactly a buffer, is one.
    sim.0.borrow_mut().scribble(6, lie(dd, BUFFER as u16));
    let mut len = None;
    card.receive(|f, _| len = f.map(<[u8]>::len));
    assert_eq!(len, Some(BUFFER));
}

#[test]
fn pieces_without_an_end_are_thrown_away() {
    let sim = sim();
    let mut card = card(&sim);
    let piece = |status: u32| {
        let mut d = [0u8; 16];
        d[8..12].copy_from_slice(&status.to_le_bytes());
        d[12..14].copy_from_slice(&2048u16.to_le_bytes());
        d
    };
    sim.0.borrow_mut().scribble(0, piece(desc::RX_DD));
    sim.0.borrow_mut().scribble(1, piece(desc::RX_DD));
    sim.0.borrow_mut().scribble(2, piece(desc::RX_DD | desc::RX_EOP));
    let mut got = Vec::new();
    assert_eq!(card.receive(|f, _| got.push(f.is_some())), 3);
    assert_eq!(got, [false], "one frame lost, said once, at its end");
    // A card that never ends a frame: a ring's worth a call, no more.
    for slot in 0..RX_DESCRIPTORS {
        sim.0.borrow_mut().scribble(slot, piece(desc::RX_DD));
    }
    let mut passed = 0;
    assert_eq!(card.receive(|_, _| passed += 1), RX_DESCRIPTORS);
    assert_eq!(passed, 0);
}

/// xorshift64: the fuzz's own, so the test is the same every run.
struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn fuzzed_hostile_receive_write_backs() {
    let sim = sim();
    let mut card = card(&sim);
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    for round in 0..3000 {
        // Some slots written with anything - DD set or not, lengths and
        // errors anything, the address junk - in and out of turn.
        for _ in 0..(random.next() % 40) {
            let slot = (random.next() % RX_DESCRIPTORS as u64) as usize;
            let mut d = [0u8; 16];
            for chunk in d.chunks_mut(8) {
                chunk.copy_from_slice(&random.next().to_le_bytes());
            }
            if random.next().is_multiple_of(3) {
                // Lengths near the edges more often.
                let edges = [0u16, 1, 13, 14, 15, 60, 1514, 2047, 2048, 2049, 4096, u16::MAX];
                d[12..14].copy_from_slice(&edges[(random.next() % edges.len() as u64) as usize].to_le_bytes());
            }
            sim.0.borrow_mut().scribble(slot, d);
        }
        let mut calls = 0;
        let taken = card.receive(|f, _| {
            calls += 1;
            if let Some(f) = f {
                assert!((desc::RX_LENGTH_MIN..=BUFFER).contains(&f.len()), "round {round}: a frame of {} bytes passed", f.len());
            }
        });
        assert!(taken <= RX_DESCRIPTORS && calls <= taken);
        assert!(card.rx_next < RX_DESCRIPTORS);
    }
    // Honest frames still come through after all that.
    let head = card.rx_next;
    sim.0.borrow_mut().registers.insert(reg::RDH, head as u32);
    sim.0.borrow_mut().registers.insert(reg::RDT, ((head + RX_DESCRIPTORS - 1) % RX_DESCRIPTORS) as u32);
    for n in 0..RX_DESCRIPTORS {
        let slot = (head + n) % RX_DESCRIPTORS;
        let physical = PHYSICAL + (layout::RX_BUFFERS + slot * BUFFER) as u64;
        sim.0.borrow_mut().scribble(slot, desc::rx_give(physical));
    }
    // The first may end a piece the lies began (one more frame lost, as
    // a real split frame's end); the second is whole.
    assert!(sim.0.borrow_mut().arrive(&frame(100, 8), 0));
    assert!(sim.0.borrow_mut().arrive(&frame(100, 9), 0));
    let mut got = Vec::new();
    card.receive(|f, _| got.push(f.map(<[u8]>::to_vec)));
    assert_eq!(got.last(), Some(&Some(frame(100, 9))));
    assert!(got.len() == 2 && (got[0].is_none() || got[0] == Some(frame(100, 8))));
}

#[test]
fn fuzzed_hostile_transmit_write_backs() {
    let sim = sim();
    sim.0.borrow_mut().hold_transmit = true;
    let mut card = card(&sim);
    let mut random = Random(0xFEED_F00D_1234_5678);
    for _ in 0..5000 {
        match random.next() % 4 {
            0 => {
                let _ = card.send(&frame(60 + (random.next() % 1400) as usize, 7));
            }
            1 => {
                let _ = card.send_checksummed(&frame(100, 8), 34, 16);
            }
            _ => {
                // DD anywhere, whether or not a frame ends there.
                let slot = (random.next() % TX_DESCRIPTORS as u64) as usize;
                let at = layout::TX_RING + slot * 16;
                card.dma.write8(at + 12, random.next() as u8);
            }
        }
        card.take_sent();
        assert!(card.tx_clean < TX_DESCRIPTORS && card.tx_tail < TX_DESCRIPTORS);
        assert!(card.free() < TX_DESCRIPTORS);
    }
}

#[test]
fn sends_plain_and_checksummed_frames() {
    let sim = sim();
    let mut card = card(&sim);
    let mut tcp = frame(74, 0x11);
    tcp[23] = 6;
    assert!(card.send(&frame(20, 5)));
    assert_eq!(card.send_checksummed(&tcp, 34, 16), Some(true));
    let mut six = frame(86, 0x22);
    six[12..14].copy_from_slice(&[0x86, 0xDD]);
    assert_eq!(card.send_checksummed(&six, 54, 6), Some(true));
    card.kick();
    let s = sim.0.borrow();
    assert_eq!(s.wire.len(), 3);
    assert_eq!(s.wire[0].len(), WIRE_MIN, "padded");
    assert_eq!(&s.wire[0][..20], &frame(20, 5)[..]);
    assert!(s.wire[0][20..].iter().all(|&b| b == 0));
    assert_eq!(s.wire[1], tcp);
    assert!(!s.sums[0].0);
    assert!(s.sums[1].0);
    assert_eq!(s.sums[1].1 & (desc::TX_TUCMD_IPV4 | desc::TX_TUCMD_TCP), desc::TX_TUCMD_IPV4 | desc::TX_TUCMD_TCP);
    assert!(s.sums[2].0);
    assert_eq!(s.sums[2].1 & (desc::TX_TUCMD_IPV4 | desc::TX_TUCMD_TCP), 0, "IPv6, UDP");
    drop(s);
    card.take_sent();
    assert_eq!(card.tx_clean, card.tx_tail);
    assert_eq!(card.tx_tail, 5, "one, then two and two");
    // What the card's context cannot say, or a short frame: the caller's.
    assert_eq!(card.send_checksummed(&tcp, 34, 7), None);
    assert_eq!(card.send_checksummed(&tcp, 30, 16), None, "IPLEN under 20");
    assert_eq!(card.send_checksummed(&frame(50, 1), 34, 16), None, "short");
    assert_eq!(card.send_checksummed(&tcp, 60, 16), None, "the sum past the frame");
    let mut arp = tcp.clone();
    arp[12..14].copy_from_slice(&[0x08, 0x06]);
    assert_eq!(card.send_checksummed(&arp, 34, 16), None);
}

#[test]
fn the_transmit_ring_fills_and_empties_round_and_round() {
    let sim = sim();
    sim.0.borrow_mut().hold_transmit = true;
    let mut card = card(&sim);
    let mut sent = 0;
    while card.send(&frame(60, sent as u8)) {
        sent += 1;
    }
    assert_eq!(sent, TX_DESCRIPTORS - 2, "one left empty, and room kept for a context and its data");
    assert!(card.transmit_full());
    assert_eq!(sim.0.borrow().register(reg::TDT) as usize, card.tx_tail, "told of everything when full");
    // Stopped, with the link up: said on the second ask, nothing sent.
    assert!(card.wait_for_link(LINK_WAIT));
    assert!(!card.stalled());
    assert!(card.stalled());
    // ... never with the link down.
    sim.0.borrow_mut().cable = false;
    assert!(!card.stalled() && !card.stalled());
    sim.0.borrow_mut().cable = true;
    // A card sending flat out between two asks: tx_clean a whole lap on,
    // at the same index - counted, so not called stopped (review round 2).
    assert!(!card.stalled());
    let at = card.tx_clean;
    card.cleaned = card.cleaned.wrapping_add(TX_DESCRIPTORS as u64);
    assert_eq!(card.tx_clean, at);
    assert!(!card.stalled(), "a lap is not a stall");
    assert!(card.stalled(), "then nothing again: stopped");
    sim.0.borrow_mut().hold_transmit = false;
    sim.0.borrow_mut().transmit();
    assert!(!card.transmit_full());
    assert_eq!(card.tx_clean, card.tx_tail);
    // Round the ring many times, mixing the kinds.
    for n in 0..3 * TX_DESCRIPTORS {
        if n % 3 == 0 {
            assert_eq!(card.send_checksummed(&frame(90, 1), 34, 6), Some(true));
        } else {
            assert!(card.send(&frame(64, 2)));
        }
        card.kick();
    }
    assert_eq!(sim.0.borrow().wire.len(), sent + 3 * TX_DESCRIPTORS);
    card.take_sent();
    assert_eq!(card.tx_clean, card.tx_tail);
}

#[test]
fn groups_in_the_multicast_table() {
    let sim = sim();
    let mut card = card(&sim);
    // mDNS's IPv4 and IPv6 groups, and IPv6's all-nodes.
    card.set_groups(&[[0x01, 0x00, 0x5E, 0x00, 0x00, 0xFB], [0x33, 0x33, 0x00, 0x00, 0x00, 0xFB], [0x33, 0x33, 0, 0, 0, 1]]);
    let s = sim.0.borrow();
    // MO 0: bits 47:36 - (byte 5 << 4 | byte 4 >> 4): 0xFB0 and 0x010.
    assert_eq!(s.register(reg::MTA + 4 * (0xFB0 >> 5)), 1 << (0xFB0 & 31));
    assert_eq!(s.register(reg::MTA), 1 << 0x010, "hash 0x010: word 0, bit 16");
    let set: u32 = (0..reg::MTA_WORDS).map(|w| s.register(reg::MTA + 4 * w).count_ones()).sum();
    assert_eq!(set, 2, "the two mDNS groups share a bit");
}

#[test]
fn interrupts_set_up_as_linux_does() {
    let sim = sim();
    let mut card = card(&sim);
    card.enable_interrupts(Interrupts::Msix { receive: 0, transmit: 1, other: 2 }, THROTTLE_DEFAULT);
    {
        let s = sim.0.borrow();
        assert_eq!(s.register(reg::GPIE), reg::GPIE_NSICR | reg::GPIE_MSIX_MODE | reg::GPIE_EIAME | reg::GPIE_PBA);
        assert_eq!(s.register(reg::IVAR0), 0x8180);
        assert_eq!(s.register(reg::IVAR_MISC), 0x8200);
        assert_eq!((s.register(reg::EIAC), s.register(reg::EIAM), s.eims), (7, 7, 7));
        assert_eq!(s.register(reg::IMS), reg::INT_LSC);
        assert_eq!(s.register(reg::eitr(2)), 200 | reg::EITR_CNT_IGNR);
    }
    assert!(card.queue_only(0) && card.queue_only(1) && !card.queue_only(2));
    // A message auto-masks its vector (EIAME): given again after, on
    // each vector.
    for vector in 0..3 {
        sim.0.borrow_mut().fire(vector);
        assert_eq!(sim.0.borrow().eims, 7 & !(1 << vector));
        if card.queue_only(vector as usize) {
            card.queue_interrupt_seen();
        } else {
            card.interrupt_seen();
        }
        assert_eq!(sim.0.borrow().eims, 7, "vector {vector} let again");
    }
    sim.0.borrow_mut().registers.insert(reg::ICR, reg::INT_LSC);
    assert_eq!(card.interrupt_seen(), reg::INT_LSC);
    assert_eq!(sim.0.borrow().register(reg::ICR), 0);
    // Two lines: receive and the rest share the first.
    let sim = self::sim();
    let mut card = self::card(&sim);
    card.enable_interrupts(Interrupts::Msix { receive: 0, transmit: 1, other: 0 }, 0);
    assert!(!card.queue_only(0) && card.queue_only(1));
    assert_eq!(sim.0.borrow().register(reg::eitr(0)), reg::EITR_CNT_IGNR);
    // MSI: every cause through ICR.
    let sim = self::sim();
    let mut card = self::card(&sim);
    card.enable_interrupts(Interrupts::Single, THROTTLE_DEFAULT);
    assert_eq!(sim.0.borrow().register(reg::IMS), reg::INTERRUPTS_SINGLE);
    assert_eq!(sim.0.borrow().register(reg::GPIE), 0);
    assert!(!card.queue_only(0));
}

#[test]
fn throttle_values() {
    assert_eq!(throttle_interval(0), 0);
    assert_eq!(throttle_interval(20_000), 200);
    assert_eq!(throttle_interval(4_000), 1000);
    // Under ~123 a second: the longest interval the field holds, not a
    // wrapped one.
    assert_eq!(throttle_interval(1), 0x7FFC);
    assert_eq!(throttle_interval(100), 0x7FFC);
    assert_eq!(throttle_interval(200), 5000 << 2);
    assert_eq!(throttle_interval(u32::MAX), 4);
}

#[test]
fn the_link_said_when_it_changes() {
    let sim = sim();
    let mut card = card(&sim);
    assert_eq!(card.link_changed(), Some(Link { up: false, speed: 10, full: false }), "the first look");
    assert_eq!(card.link_changed(), None);
    card.wait_for_link(LINK_WAIT);
    assert_eq!(card.link_changed(), Some(Link { up: true, speed: 1000, full: true }));
    assert_eq!(card.link_changed(), None);
    sim.0.borrow_mut().cable = false;
    assert_eq!(card.link_changed().map(|l| l.up), Some(false));
}

#[test]
fn quiet_before_sleep() {
    let sim = sim();
    let mut card = card(&sim);
    card.enable_interrupts(Interrupts::Msix { receive: 0, transmit: 1, other: 2 }, 0);
    card.quiesce();
    let s = sim.0.borrow();
    assert_eq!(s.register(reg::IMC), u32::MAX);
    assert_eq!(s.eims, 0);
    assert_eq!(s.register(reg::RCTL) & reg::RCTL_EN, 0);
    assert_eq!(s.register(reg::TCTL) & reg::TCTL_EN, 0);
    assert_eq!(s.register(reg::RXDCTL) | s.register(reg::TXDCTL), 0);
    assert_eq!(s.register(reg::CTRL_EXT) & reg::CTRL_EXT_DRV_LOAD, 0, "the card given back to the firmware");
}

#[test]
fn too_little_dma_is_refused() {
    let sim = sim();
    let base = sim.0.borrow_mut().memory.as_mut_ptr();
    // SAFETY: as in `dma`, a smaller part of it.
    let short = unsafe { Dma::new(base, PHYSICAL, layout::NEEDED - 1) };
    assert_eq!(Card::start(sim.clone(), short, Mac::I82576).err(), Some(Refusal::Dma));
    // SAFETY: as in `dma`.
    let odd = unsafe { Dma::new(base, PHYSICAL + 8, layout::NEEDED) };
    assert_eq!(Card::start(sim.clone(), odd, Mac::I82576).err(), Some(Refusal::Dma));
}
