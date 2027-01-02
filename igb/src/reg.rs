//! The registers the driver uses: offsets into BAR 0, and their bits
//! (Intel's 82576 datasheet, chapter 8; the same offsets on the 82580,
//! I350 and I210 for everything here; Linux's e1000_regs.h and
//! e1000_defines.h for the names). Queue 0's registers at their igb
//! places (0xC000, 0xE000), not the e1000-compatible aliases.

/// Device control: full duplex, PCIe master disable, link reset, set
/// link up, force speed and duplex, reset (clears itself), flow
/// control, VLAN mode, PHY reset.
pub const CTRL: usize = 0x0000;
pub const CTRL_GIO_MASTER_DISABLE: u32 = 1 << 2;
pub const CTRL_LRST: u32 = 1 << 3;
pub const CTRL_SLU: u32 = 1 << 6;
pub const CTRL_FRCSPD: u32 = 1 << 11;
pub const CTRL_FRCDPX: u32 = 1 << 12;
pub const CTRL_RST: u32 = 1 << 26;
/// Pause frames obeyed and sent: cleared, since the PHY is not told to
/// advertise pause (QEMU's card sets both after every negotiation).
pub const CTRL_RFCE: u32 = 1 << 27;
pub const CTRL_TFCE: u32 = 1 << 28;
pub const CTRL_VME: u32 = 1 << 30;
pub const CTRL_PHY_RST: u32 = 1 << 31;

/// Device status: full duplex, link up, which function of the chip this
/// is (bits 3:2), speed (7:6), PCIe master still active.
pub const STATUS: usize = 0x0008;
pub const STATUS_FD: u32 = 1 << 0;
pub const STATUS_LU: u32 = 1 << 1;
pub const STATUS_FUNC_SHIFT: u32 = 2;
pub const STATUS_FUNC_MASK: u32 = 0x3 << 2;
pub const STATUS_SPEED_SHIFT: u32 = 6;
pub const STATUS_SPEED_MASK: u32 = 0x3 << 6;
pub const STATUS_GIO_MASTER_ENABLE: u32 = 1 << 19;

/// EEPROM/flash control: the NVM was read at reset (AUTO_RD); on the
/// I210 and I211, a flash is present (else the iNVM is all there is).
pub const EECD: usize = 0x0010;
pub const EECD_AUTO_RD: u32 = 1 << 9;
pub const EECD_FLASH_DETECTED_I210: u32 = 1 << 19;

/// EEPROM read: start (0), done (1), word address (15:2), data (31:16)
/// - igb's layout, not the 82540's.
pub const EERD: usize = 0x0014;
pub const EERD_START: u32 = 1 << 0;
pub const EERD_DONE: u32 = 1 << 1;
pub const EERD_ADDR_SHIFT: u32 = 2;
pub const EERD_ADDR_MASK: u32 = 0x3FFF;
pub const EERD_DATA_SHIFT: u32 = 16;

/// Extended control: the link mode (23:22, 0 = the internal copper PHY)
/// and "a driver is loaded" (DRV_LOAD, for the manageability firmware).
pub const CTRL_EXT: usize = 0x0018;
pub const CTRL_EXT_LINK_MODE_MASK: u32 = 0x3 << 22;
pub const CTRL_EXT_DRV_LOAD: u32 = 1 << 28;

/// Interrupt cause (read; cleared by the read in the modes used here),
/// mask set, mask clear.
pub const ICR: usize = 0x00C0;
pub const IMS: usize = 0x00D0;
pub const IMC: usize = 0x00D8;
/// Causes: transmit descriptor written back, link status change,
/// receive descriptors low, receive overrun, receive descriptor written
/// back.
pub const INT_TXDW: u32 = 1 << 0;
pub const INT_LSC: u32 = 1 << 2;
pub const INT_RXDMT0: u32 = 1 << 4;
pub const INT_RXO: u32 = 1 << 6;
pub const INT_RXDW: u32 = 1 << 7;
/// The causes MSI or a pin interrupts for.
pub const INTERRUPTS_SINGLE: u32 = INT_TXDW | INT_LSC | INT_RXDMT0 | INT_RXO | INT_RXDW;
/// In MSI-X mode only the link change goes through ICR (to the
/// "other" vector); the queues have vectors of their own.
pub const INTERRUPTS_OTHER: u32 = INT_LSC;

/// Receive control: on, the promiscuous modes (left clear), long
/// frames, the multicast offset (13:12, left 0), broadcasts, the VLAN
/// filter, strip the CRC.
pub const RCTL: usize = 0x0100;
pub const RCTL_EN: u32 = 1 << 1;
pub const RCTL_SBP: u32 = 1 << 2;
pub const RCTL_UPE: u32 = 1 << 3;
pub const RCTL_MPE: u32 = 1 << 4;
pub const RCTL_LPE: u32 = 1 << 5;
pub const RCTL_BAM: u32 = 1 << 15;
pub const RCTL_VFE: u32 = 1 << 18;
pub const RCTL_SECRC: u32 = 1 << 26;

/// Transmit control: on, pad short frames, the collision threshold and
/// distance (Linux igb's 15 and 63), retransmit on late collision.
pub const TCTL: usize = 0x0400;
pub const TCTL_EN: u32 = 1 << 1;
pub const TCTL_PSP: u32 = 1 << 3;
pub const TCTL_CT: u32 = 15 << 4;
pub const TCTL_COLD: u32 = 63 << 12;
/// The whole fields, cleared before CT and COLD are set (Linux's
/// E1000_TCTL_CT, E1000_TCTL_COLD).
pub const TCTL_CT_MASK: u32 = 0xFF << 4;
pub const TCTL_COLD_MASK: u32 = 0x3FF << 12;
pub const TCTL_RTLC: u32 = 1 << 24;

/// Manageability: the firmware blocks PHY resets.
pub const MANC: usize = 0x5820;
pub const MANC_BLK_PHY_RST_ON_IDE: u32 = 1 << 18;

/// Management EEPROM control: the PHY's configuration from the NVM is
/// done, port 0's bit (port n's is this << n).
pub const EEMNGCTL: usize = 0x1010;
pub const EEMNGCTL_CFG_DONE_PORT_0: u32 = 1 << 18;
/// The I210's and I211's EEMNGCTL, with the same CFG_DONE bits (Linux's
/// E1000_EEMNGCTL_I210, `igb_get_cfg_done_i210`).
pub const EEMNGCTL_I210: usize = 0x12030;
/// GCR: PCIe control. On parts whose capability is version 1 (no
/// CAP_VER2) the completion timeout is set here (10 ms, as Linux's
/// `igb_set_pcie_completion_timeout`); on all, requests that time out
/// are not sent again (CMPL_TMOUT_RESEND cleared).
pub const GCR: usize = 0x5B00;
pub const GCR_CMPL_TMOUT_MASK: u32 = 0xF000;
pub const GCR_CMPL_TMOUT_10MS: u32 = 0x1000;
pub const GCR_CMPL_TMOUT_RESEND: u32 = 1 << 16;
pub const GCR_CAP_VER2: u32 = 1 << 18;

/// General purpose interrupt enable: ICR cleared by any read (NSICR),
/// MSI-X mode, auto-mask on MSI-X (EIAME), PBA support.
pub const GPIE: usize = 0x1514;
pub const GPIE_NSICR: u32 = 1 << 0;
pub const GPIE_MSIX_MODE: u32 = 1 << 4;
pub const GPIE_EIAME: u32 = 1 << 30;
pub const GPIE_PBA: u32 = 1 << 31;

/// Extended interrupts (MSI-X): mask set, mask clear, auto clear, auto
/// mask - a bit per vector.
pub const EIMS: usize = 0x1524;
pub const EIMC: usize = 0x1528;
pub const EIAC: usize = 0x152C;
pub const EIAM: usize = 0x1530;

/// Each vector's throttle: the interval in bits 14:2 (quarter
/// microseconds as written, Linux igb's IGB_20K_ITR = 196 for 20000 a
/// second), and "do not count from here" (CNT_IGNR) on every write.
pub const fn eitr(vector: u8) -> usize {
    0x1680 + 4 * vector as usize
}
pub const EITR_INTERVAL_MASK: u32 = 0x7FFC;
pub const EITR_CNT_IGNR: u32 = 1 << 31;
/// The vectors written here: an 82576 has 25, the I210 5; the driver
/// uses three at most.
pub const VECTORS_USED_MAX: u8 = 3;

/// Which vector each cause sends: IVAR0's byte 0 is receive queue 0,
/// byte 1 transmit queue 0 - the same on 82576, 82580, I350 and I210 -
/// each a vector and VALID. IVAR_MISC's byte 1 is the "other" causes.
pub const IVAR0: usize = 0x1700;
pub const IVAR_MISC: usize = 0x1740;
pub const IVAR_VALID: u32 = 0x80;

/// Receive checksums: IP, TCP/UDP; PCSD left clear (the checksum, not
/// the RSS hash, in the write-back).
pub const RXCSUM: usize = 0x5000;
pub const RXCSUM_IPOFLD: u32 = 1 << 8;
pub const RXCSUM_TUOFLD: u32 = 1 << 9;

/// The multicast table (e1000's, at e1000's offset).
pub const MTA: usize = e1000::reg::MTA;
pub const MTA_WORDS: usize = e1000::reg::MTA_WORDS;
/// The receive addresses: 16 pairs, the first the card's own.
/// Receive address `n`: 0-15 at 0x5400, then the rest at 0x54E0
/// (Linux's E1000_RAL/E1000_RAH).
pub const fn ral(n: usize) -> usize {
    if n < 16 { 0x5400 + 8 * n } else { 0x54E0 + 8 * (n - 16) }
}
pub const fn rah(n: usize) -> usize {
    ral(n) + 4
}
/// How many receive addresses each has (Linux's `rar_entry_count`):
/// all cleared but the first, so none left by firmware or an earlier
/// system keeps taking frames.
pub const fn rar_entries(mac: crate::Mac) -> usize {
    match mac {
        crate::Mac::I82576 | crate::Mac::I82580 => 24,
        crate::Mac::I350 => 32,
        crate::Mac::I210 | crate::Mac::I211 => 16,
    }
}
pub const RAH_AV: u32 = 1 << 31;
/// The VLAN filter table: 128 words.
pub const VFTA: usize = 0x5600;
pub const VFTA_WORDS: usize = 128;

/// The software/firmware semaphore: SMBI (the hardware sets it on a read
/// that finds it clear), SWESMBI; and the resources' bits, software's in
/// 15:0, firmware's the same in 31:16.
pub const SWSM: usize = 0x5B50;
pub const SWSM_SMBI: u32 = 1 << 0;
pub const SWSM_SWESMBI: u32 = 1 << 1;
pub const SW_FW_SYNC: usize = 0x5B5C;
pub const SWFW_EEP: u32 = 0x01;
/// The PHY's bit, by function: PHY0-PHY3.
pub const fn swfw_phy(function: u8) -> u32 {
    match function {
        0 => 0x02,
        1 => 0x04,
        2 => 0x20,
        _ => 0x40,
    }
}

/// Queue 0's receive ring: base (low, high), length in bytes, the
/// split-and-replication control, head, tail, descriptor control.
pub const RDBAL: usize = 0xC000;
pub const RDBAH: usize = 0xC004;
pub const RDLEN: usize = 0xC008;
pub const SRRCTL: usize = 0xC00C;
pub const RDH: usize = 0xC010;
pub const RDT: usize = 0xC018;
pub const RXDCTL: usize = 0xC028;
/// SRRCTL: the packet buffer in KiB (6:0), the advanced one-buffer
/// descriptor type.
pub const SRRCTL_BSIZEPKT_KIB: u32 = 2;
pub const SRRCTL_DESCTYPE_ADV_ONEBUF: u32 = 0x0200_0000;
/// RXDCTL and TXDCTL: prefetch (4:0), host (12:8) and write-back (20:16)
/// thresholds, the queue on (bit 25).
pub const XDCTL_ENABLE: u32 = 1 << 25;
pub const fn xdctl(prefetch: u32, host: u32, writeback: u32) -> u32 {
    (prefetch & 0x1F) | (host & 0x1F) << 8 | (writeback & 0x1F) << 16
}

/// Queue 0's transmit ring, the same way.
pub const TDBAL: usize = 0xE000;
pub const TDBAH: usize = 0xE004;
pub const TDLEN: usize = 0xE008;
pub const TDH: usize = 0xE010;
pub const TDT: usize = 0xE018;
pub const TXDCTL: usize = 0xE028;

/// The I210's and I211's iNVM: 64 words of one-time-programmed records.
pub const fn invm_data(n: usize) -> usize {
    0x12120 + 4 * n
}
pub const INVM_WORDS: usize = 64;

/// The MDI control register and its bits are e1000's (the I219's start
/// uses them too): `e1000::pch::mdi`.
pub use e1000::pch::mdi::MDIC;

/// How far into BAR 0 the driver reaches: the iNVM's last word.
pub const NEEDED: usize = invm_data(INVM_WORDS - 1) + 4;
