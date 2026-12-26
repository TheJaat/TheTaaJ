//! Generation 9's DDI buffer translations (k217-kms-2's review): the
//! voltage swing and pre-emphasis each DDI_BUF_TRANS entry drives, per
//! part and per signal.
//!
//! DDI_BUF_CTL picks an entry (0-8 for DisplayPort's levels, `aux::
//! level_entry`; 9 for HDMI), but the entries themselves are registers
//! (DDI_BUF_TRANS_LO and _HI, ten pairs per DDI) that nothing but the
//! driver fills: the firmware does at boot, and an S3 sleep resets them
//! to 0 - a port driven from empty entries sends nothing a monitor can
//! lock to. So every generation 9 enable writes them, as Linux's i915
//! does (hsw_prepare_dp_ddi_buffers, hsw_prepare_hdmi_ddi_buffers):
//! DisplayPort's (or a low-voltage-swing panel's eDP) table into entries
//! 0-8 - 0-9 on DDI A and E, the only ones that can select a tenth - and
//! HDMI's level into entry 9.
//!
//! The values are Intel's, per part (Vol 12, "DDI Buffer Translations",
//! Skylake and Kaby Lake volumes), as i915's intel_ddi_buf_trans.c lists
//! them: the desktop and halo (H/S), the U (ULT) and the Y (ULX) parts of
//! Skylake, and of Kaby Lake - whose tables Coffee Lake, Whiskey Lake,
//! Comet Lake and Amber Lake use. The third column of i915's tables (the
//! I/O current boost, DISPIO_CR_TX_BMU_CR0 at 0x6C00C, three bits per
//! port from bit 8, a disable bit per port from 23) is not written: at a
//! boot the firmware's stays; after a sleep the register's reset value is
//! not known here, so the entries with bit 31 set in their first word -
//! the ones i915 gives a boost of 3 - may drive weaker than Intel meant
//! (not done; the journal says so).

/// One entry: DDI_BUF_TRANS_LO, DDI_BUF_TRANS_HI.
pub type Entry = (u32, u32);

/// Which part's tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    SkylakeHs,
    SkylakeU,
    SkylakeY,
    /// Kaby Lake and the parts after it with its tables.
    KabyHs,
    KabyU,
    KabyY,
}

/// The U (ULT) parts' ids (i915's subplatform_ult_ids for these
/// generations: Skylake, Kaby Lake, Coffee Lake U, Whiskey Lake U, Comet
/// Lake U).
const ULT: &[u16] = &[
    0x1906, 0x1913, 0x1916, 0x1921, 0x1923, 0x1926, 0x1927, // Skylake
    0x5906, 0x5913, 0x5916, 0x5921, 0x5926, // Kaby Lake
    0x3EA5, 0x3EA6, 0x3EA7, 0x3EA8, 0x3EA9, // Coffee Lake U
    0x3EA0, 0x3EA1, 0x3EA2, 0x3EA3, 0x3EA4, // Whiskey Lake U
    0x9B21, 0x9B41, 0x9BAA, 0x9BAC, 0x9BCA, 0x9BCC, // Comet Lake U
];
/// The Y (ULX) parts' ids (i915's subplatform_ulx_ids: Skylake, Kaby
/// Lake, Amber Lake).
const ULX: &[u16] = &[0x190E, 0x1915, 0x191E, 0x590E, 0x5915, 0x591E, 0x591C, 0x87C0, 0x87CA];

impl Part {
    /// The tables of generation 9 device `device` (its PCI id).
    pub fn of(device: u16) -> Part {
        let skylake = device & 0xFF00 == 0x1900;
        match (skylake, ULT.contains(&device), ULX.contains(&device)) {
            (true, true, _) => Part::SkylakeU,
            (true, _, true) => Part::SkylakeY,
            (true, _, _) => Part::SkylakeHs,
            (false, true, _) => Part::KabyU,
            (false, _, true) => Part::KabyY,
            (false, _, _) => Part::KabyHs,
        }
    }

    /// DisplayPort's nine levels.
    pub fn dp(self) -> &'static [Entry] {
        match self {
            Part::SkylakeHs => &SKL_DP,
            Part::SkylakeU => &SKL_U_DP,
            Part::SkylakeY => &SKL_Y_DP,
            Part::KabyHs => &KBL_DP,
            Part::KabyU => &KBL_U_DP,
            Part::KabyY => &KBL_Y_DP,
        }
    }

    /// A panel's low-voltage-swing levels (eDP 1.4), ten.
    pub fn edp_low_vswing(self) -> &'static [Entry] {
        match self {
            Part::SkylakeHs | Part::KabyHs => &SKL_EDP,
            Part::SkylakeU | Part::KabyU => &SKL_U_EDP,
            Part::SkylakeY | Part::KabyY => &SKL_Y_EDP,
        }
    }

    /// HDMI's levels, eleven; the VBT picks one (`HDMI_DEFAULT` if not).
    pub fn hdmi(self) -> &'static [Entry] {
        match self {
            Part::SkylakeY | Part::KabyY => &SKL_Y_HDMI,
            _ => &SKL_HDMI,
        }
    }
}

/// HDMI's level when the VBT names none (or one past the table).
pub const HDMI_DEFAULT: u8 = 8;

/// How many of a DisplayPort table's entries DDI `port` can select: ten
/// on A and E, nine on the others (entry 9 is HDMI's there).
pub fn dp_entries(port: u8, table: &[Entry]) -> usize {
    table.len().min(if port == 0 || port == 4 { 10 } else { 9 })
}

/// DDI_BUF_TRANS_LO of DDI `port`'s entry `entry`; HI is 4 after it.
pub const fn trans_lo(port: u8, entry: u8) -> u32 {
    0x6_4E00 + 0x60 * port as u32 + 8 * entry as u32
}
pub const fn trans_hi(port: u8, entry: u8) -> u32 {
    trans_lo(port, entry) + 4
}

const SKL_DP: [Entry; 9] = [
    (0x0000_2016, 0xA0),
    (0x0000_5012, 0x9B),
    (0x0000_7011, 0x88),
    (0x8000_9010, 0xC0),
    (0x0000_2016, 0x9B),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xC0),
    (0x0000_2016, 0xDF),
    (0x8000_5012, 0xC0),
];
const SKL_U_DP: [Entry; 9] = [
    (0x0000_201B, 0xA2),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xCD),
    (0x8000_9010, 0xC0),
    (0x0000_201B, 0x9D),
    (0x8000_5012, 0xC0),
    (0x8000_7011, 0xC0),
    (0x0000_2016, 0x88),
    (0x8000_5012, 0xC0),
];
const SKL_Y_DP: [Entry; 9] = [
    (0x0000_0018, 0xA2),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xCD),
    (0x8000_9010, 0xC0),
    (0x0000_0018, 0x9D),
    (0x8000_5012, 0xC0),
    (0x8000_7011, 0xC0),
    (0x0000_0018, 0x88),
    (0x8000_5012, 0xC0),
];
const KBL_DP: [Entry; 9] = [
    (0x0000_2016, 0xA0),
    (0x0000_5012, 0x9B),
    (0x0000_7011, 0x88),
    (0x8000_9010, 0xC0),
    (0x0000_2016, 0x9B),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xC0),
    (0x0000_2016, 0x97),
    (0x8000_5012, 0xC0),
];
const KBL_U_DP: [Entry; 9] = [
    (0x0000_201B, 0xA1),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xCD),
    (0x8000_9010, 0xC0),
    (0x0000_201B, 0x9D),
    (0x8000_5012, 0xC0),
    (0x8000_7011, 0xC0),
    (0x0000_2016, 0x4F),
    (0x8000_5012, 0xC0),
];
const KBL_Y_DP: [Entry; 9] = [
    (0x0000_1017, 0xA1),
    (0x0000_5012, 0x88),
    (0x8000_7011, 0xCD),
    (0x8000_800F, 0xC0),
    (0x0000_1017, 0x9D),
    (0x8000_5012, 0xC0),
    (0x8000_7011, 0xC0),
    (0x0000_1017, 0x4C),
    (0x8000_5012, 0xC0),
];
const SKL_EDP: [Entry; 10] = [
    (0x0000_0018, 0xA8),
    (0x0000_4013, 0xA9),
    (0x0000_7011, 0xA2),
    (0x0000_9010, 0x9C),
    (0x0000_0018, 0xA9),
    (0x0000_6013, 0xA2),
    (0x0000_7011, 0xA6),
    (0x0000_0018, 0xAB),
    (0x0000_7013, 0x9F),
    (0x0000_0018, 0xDF),
];
const SKL_U_EDP: [Entry; 10] = [
    (0x0000_0018, 0xA8),
    (0x0000_4013, 0xA9),
    (0x0000_7011, 0xA2),
    (0x0000_9010, 0x9C),
    (0x0000_0018, 0xA9),
    (0x0000_6013, 0xA2),
    (0x0000_7011, 0xA6),
    (0x0000_2016, 0xAB),
    (0x0000_5013, 0x9F),
    (0x0000_0018, 0xDF),
];
const SKL_Y_EDP: [Entry; 10] = [
    (0x0000_0018, 0xA8),
    (0x0000_4013, 0xAB),
    (0x0000_7011, 0xA4),
    (0x0000_9010, 0xDF),
    (0x0000_0018, 0xAA),
    (0x0000_6013, 0xA4),
    (0x0000_7011, 0x9D),
    (0x0000_0018, 0xA0),
    (0x0000_6012, 0xDF),
    (0x0000_0018, 0x8A),
];
const SKL_HDMI: [Entry; 11] = [
    (0x0000_0018, 0xAC),
    (0x0000_5012, 0x9D),
    (0x0000_7011, 0x88),
    (0x0000_0018, 0xA1),
    (0x0000_0018, 0x98),
    (0x0000_4013, 0x88),
    (0x8000_6012, 0xCD),
    (0x0000_0018, 0xDF),
    (0x8000_3015, 0xCD),
    (0x8000_3015, 0xC0),
    (0x8000_0018, 0xC0),
];
const SKL_Y_HDMI: [Entry; 11] = [
    (0x0000_0018, 0xA1),
    (0x0000_5012, 0xDF),
    (0x8000_7011, 0xCB),
    (0x0000_0018, 0xA4),
    (0x0000_0018, 0x9D),
    (0x0000_4013, 0x80),
    (0x8000_6013, 0xC0),
    (0x0000_0018, 0x8A),
    (0x8000_3015, 0xC0),
    (0x8000_3015, 0xC0),
    (0x8000_0018, 0xC0),
];
