//! The Video BIOS Table: what the firmware says of the machine's display
//! outputs - which DDIs are wired, to what kind of socket, on which DDC
//! pins (Intel's "IGD OpRegion / Software SCI" specification for where it
//! is; the VBT's layout as Intel documents it for its GOP and VBIOS, the
//! "BIOS Data Block" chapter).
//!
//! It lies in the OpRegion's fourth mailbox, at 0x400, up to 6 KiB (the
//! OpRegion's header says it is there: MBOX_VBT). A newer firmware may
//! put a bigger one elsewhere (RVDA, OpRegion 2.1): not read in this step
//! - without it, the outputs are found by trying each DDI the straps say
//! is present.
//!
//! Layout:
//! - the VBT header: "$VBT" and the part's name (20 bytes), version (u16
//!   at 0x14), header size (0x16), the VBT's size (0x18), checksum (0x1A),
//!   and the BDB's offset (u32 at 0x1C);
//! - the BDB header: "BIOS_DATA_BLOCK " (16 bytes), version (u16 at 16),
//!   header size (18), the BDB's size (20);
//! - then blocks: an id (u8), a size (u16), the data. Block 2, "general
//!   definitions": 5 bytes (the CRT's DDC pin, DPMS bits, the boot
//!   display, and the size of a child device's entry), then child
//!   devices - one per output, of that size each.
//!
//! In a child device: its type (u16 at 2: the bits below), the HDMI level
//! shifter (bits 4:0 of byte 7, from BDB version 158), its DVO port (byte
//! 16: which DDI), DDC pin (byte 19: on generation 9, the GMBUS pin pair)
//! and lane reversal (bit 1 of byte 23, from version 184). For a laptop's
//! panel (k217-kms-2's review): block 40 ("LFP options") names the panel
//! type (its first byte, 0-15), and block 27 ("eDP") its drive levels -
//! a u64 at 204 (version 173 on), a nibble per panel type, 0 meaning the
//! eDP 1.4 low-voltage-swing tables (Linux's intel_vbt_defs.h gives the
//! same layout). Every offset is checked against the sizes the table
//! itself gives: a broken VBT is no outputs, never a read past it.

use alloc::vec::Vec;

/// Where the VBT is in the OpRegion, and the most it may be there.
pub const OPREGION_VBT: usize = 0x400;
pub const OPREGION_VBT_MAX: usize = 0x1800;
/// The OpRegion header's mailbox word bit for the VBT (mailbox 4).
pub const MBOX_VBT: u32 = 1 << 3;

const VBT_SIGNATURE: &[u8; 4] = b"$VBT";
const BDB_SIGNATURE: &[u8; 16] = b"BIOS_DATA_BLOCK ";
const BLOCK_GENERAL_DEFINITIONS: u8 = 2;
const BLOCK_EDP: u8 = 27;
const BLOCK_LFP_OPTIONS: u8 = 40;
/// Block 27's drive levels per panel type: a u64 at 204 (after the 16
/// power sequences of 10 bytes, the colour depth, 16 two-byte fast link
/// settings, the MSA delay and two u16s).
const EDP_VSWING_PREEMPH: usize = 204;
/// The BDB versions that brought each field.
const VERSION_HDMI_LEVEL: u16 = 158;
const VERSION_EDP_VSWING: u16 = 173;
const VERSION_LANE_REVERSAL: u16 = 184;
/// Block 2's own bytes before its child devices.
const GENERAL_DEFINITIONS_HEAD: usize = 5;

/// A child device's type bits (u16 at 2).
pub mod device_type {
    pub const DISPLAYPORT: u16 = 1 << 2;
    pub const TMDS: u16 = 1 << 4;
    pub const NOT_HDMI: u16 = 1 << 11;
    pub const INTERNAL: u16 = 1 << 12;
}

/// A child device's DVO port (byte 16): which DDI, and as what.
pub mod dvo {
    pub const HDMI_A: u8 = 0;
    pub const HDMI_B: u8 = 1;
    pub const HDMI_C: u8 = 2;
    pub const HDMI_D: u8 = 3;
    pub const DP_B: u8 = 7;
    pub const DP_C: u8 = 8;
    pub const DP_D: u8 = 9;
    pub const DP_A: u8 = 10;
    pub const DP_E: u8 = 11;
    pub const HDMI_E: u8 = 12;
}

const CHILD_TYPE: usize = 2;
const CHILD_HDMI_LEVEL: usize = 7;
const CHILD_DVO_PORT: usize = 16;
const CHILD_DDC_PIN: usize = 19;
/// Byte 23's bit 1: the port's lanes wired in reverse order.
const CHILD_LANE_FLAGS: usize = 23;
const LANE_REVERSAL: u8 = 1 << 1;
/// The bytes a child device needs to have for these to be read.
const CHILD_MIN: usize = CHILD_DDC_PIN + 1;

/// One output the firmware describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// The DDI: 0 for A ... 4 for E.
    pub port: u8,
    /// DisplayPort signalling (eDP or DP).
    pub dp: bool,
    /// HDMI (or DVI) signalling.
    pub hdmi: bool,
    /// The machine's own panel.
    pub internal: bool,
    /// The GMBUS pin pair its DDC is on (HDMI), 0 if the table says none.
    pub ddc_pin: u8,
    /// The DDI_BUF_TRANS entry the firmware asks for HDMI (bits 4:0 of
    /// byte 7); None from a VBT older than version 158.
    pub hdmi_level: Option<u8>,
    /// The port's lanes reversed on the board (DDI_BUF_CTL's port
    /// reversal must be set again after a sleep); false before 184.
    pub lane_reversal: bool,
    /// A panel whose VBT asks for eDP's low-voltage-swing drive tables.
    pub low_vswing: bool,
}

/// What a VBT was refused for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NoVbt,
    BadHeader,
    NoBdb,
    NoOutputs,
}

/// The VBT's outputs: from its bytes (`vbt` starts at "$VBT").
pub fn outputs(vbt: &[u8]) -> Result<Vec<Output>, Error> {
    if vbt.len() < 0x20 || &vbt[..4] != VBT_SIGNATURE {
        return Err(Error::NoVbt);
    }
    let u16_at = |bytes: &[u8], at: usize| bytes.get(at..at + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let vbt_size = u16_at(vbt, 0x18).ok_or(Error::BadHeader)?;
    let bdb_offset = vbt.get(0x1C..0x20).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or(Error::BadHeader)?;
    if vbt_size > vbt.len() || bdb_offset >= vbt_size {
        return Err(Error::BadHeader);
    }
    let vbt = &vbt[..vbt_size];
    let bdb = &vbt[bdb_offset..];
    if bdb.len() < 22 || &bdb[..16] != BDB_SIGNATURE {
        return Err(Error::NoBdb);
    }
    let version = u16_at(bdb, 16).ok_or(Error::NoBdb)? as u16;
    let header = u16_at(bdb, 18).ok_or(Error::NoBdb)?;
    let size = u16_at(bdb, 20).ok_or(Error::NoBdb)?.min(bdb.len());
    if header < 22 || header > size {
        return Err(Error::NoBdb);
    }
    let (mut general, mut edp, mut lfp) = (None, None, None);
    let mut at = header;
    while at + 3 <= size {
        let id = bdb[at];
        let length = u16_at(bdb, at + 1).ok_or(Error::NoBdb)?;
        // A block past the table's end: the walk ends there - an error
        // only if the outputs' block was not found before it.
        let Some(data) = bdb.get(at + 3..at + 3 + length).filter(|_| at + 3 + length <= size) else {
            if general.is_some() {
                break;
            }
            return Err(Error::NoBdb);
        };
        match id {
            BLOCK_GENERAL_DEFINITIONS => general = Some(data),
            BLOCK_EDP => edp = Some(data),
            BLOCK_LFP_OPTIONS => lfp = Some(data),
            // Id 0 (and 0xFF): past the last block.
            0 | 0xFF => break,
            _ => {}
        }
        at += 3 + length;
    }
    let mut found = children(general.ok_or(Error::NoOutputs)?, version)?;
    let low_vswing = low_vswing(version, edp, lfp);
    for output in found.iter_mut().filter(|o| o.internal) {
        output.low_vswing = low_vswing;
    }
    Ok(found)
}

/// Whether the panel's drive levels are eDP's low-voltage-swing ones: its
/// type's nibble of block 27's u64 is 0. False when the table is older,
/// either block is missing or short, or the panel type is not 0-15.
fn low_vswing(version: u16, edp: Option<&[u8]>, lfp: Option<&[u8]>) -> bool {
    if version < VERSION_EDP_VSWING {
        return false;
    }
    let (Some(edp), Some(&panel_type)) = (edp, lfp.and_then(|b| b.first())) else { return false };
    let Some(bytes) = edp.get(EDP_VSWING_PREEMPH..EDP_VSWING_PREEMPH + 8) else { return false };
    if panel_type > 15 {
        return false;
    }
    let levels = u64::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]]);
    levels >> (4 * u32::from(panel_type)) & 0xF == 0
}

/// Block 2's child devices, those that are outputs this driver knows.
fn children(block: &[u8], version: u16) -> Result<Vec<Output>, Error> {
    let child_size = usize::from(*block.get(GENERAL_DEFINITIONS_HEAD - 1).ok_or(Error::NoOutputs)?);
    if child_size < CHILD_MIN {
        return Err(Error::NoOutputs);
    }
    let mut found = Vec::new();
    for child in block[GENERAL_DEFINITIONS_HEAD..].chunks_exact(child_size) {
        let kind = u16::from_le_bytes([child[CHILD_TYPE], child[CHILD_TYPE + 1]]);
        // An empty slot.
        if kind == 0 {
            continue;
        }
        let port = match child[CHILD_DVO_PORT] {
            dvo::HDMI_A | dvo::DP_A => 0,
            dvo::HDMI_B | dvo::DP_B => 1,
            dvo::HDMI_C | dvo::DP_C => 2,
            dvo::HDMI_D | dvo::DP_D => 3,
            dvo::HDMI_E | dvo::DP_E => 4,
            // LVDS, TV, CRT, MIPI ...: not this driver's.
            _ => continue,
        };
        let dp = kind & device_type::DISPLAYPORT != 0;
        let hdmi = kind & device_type::TMDS != 0 && kind & device_type::NOT_HDMI == 0;
        if !dp && !hdmi {
            continue;
        }
        found.push(Output {
            port,
            dp,
            hdmi,
            internal: kind & device_type::INTERNAL != 0,
            ddc_pin: child[CHILD_DDC_PIN],
            hdmi_level: (version >= VERSION_HDMI_LEVEL).then_some(child[CHILD_HDMI_LEVEL] & 0x1F),
            lane_reversal: version >= VERSION_LANE_REVERSAL && child.get(CHILD_LANE_FLAGS).is_some_and(|&b| b & LANE_REVERSAL != 0),
            low_vswing: false,
        });
    }
    if found.is_empty() {
        Err(Error::NoOutputs)
    } else {
        Ok(found)
    }
}

/// The VBT inside an OpRegion's bytes: from 0x400, if the header's
/// signature and mailbox word say it is there.
pub fn in_opregion(opregion: &[u8]) -> Option<&[u8]> {
    if opregion.get(..16) != Some(&crate::igd_opregion::SIGNATURE[..]) {
        return None;
    }
    let mboxes = opregion.get(0x58..0x5C).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))?;
    if mboxes & MBOX_VBT == 0 {
        return None;
    }
    let vbt = opregion.get(OPREGION_VBT..)?;
    Some(&vbt[..vbt.len().min(OPREGION_VBT_MAX)])
}

/// A VBT with these child devices, as a firmware lays one out - for the
/// tests, and for the fuzz target.
#[cfg(test)]
pub fn build(children: &[[u8; 38]]) -> Vec<u8> {
    build_with(228, children, &[])
}

/// A VBT of BDB `version` with these child devices and other blocks (id,
/// data) after them.
#[cfg(test)]
pub fn build_with(version: u16, children: &[[u8; 38]], blocks: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut block = alloc::vec![0u8; GENERAL_DEFINITIONS_HEAD];
    block[GENERAL_DEFINITIONS_HEAD - 1] = 38;
    for child in children {
        block.extend_from_slice(child);
    }
    let mut body = Vec::new();
    // Block 1 (general features), four bytes, before block 2.
    body.push(1);
    body.extend_from_slice(&4u16.to_le_bytes());
    body.extend_from_slice(&[0; 4]);
    // An empty block 254, which nothing reads.
    body.push(254);
    body.extend_from_slice(&0u16.to_le_bytes());
    body.push(BLOCK_GENERAL_DEFINITIONS);
    body.extend_from_slice(&(block.len() as u16).to_le_bytes());
    body.extend_from_slice(&block);
    for (id, data) in blocks {
        body.push(*id);
        body.extend_from_slice(&(data.len() as u16).to_le_bytes());
        body.extend_from_slice(data);
    }
    let mut bdb = Vec::new();
    bdb.extend_from_slice(BDB_SIGNATURE);
    bdb.extend_from_slice(&version.to_le_bytes());
    bdb.extend_from_slice(&22u16.to_le_bytes());
    bdb.extend_from_slice(&((22 + body.len()) as u16).to_le_bytes());
    bdb.extend_from_slice(&body);
    let mut vbt = alloc::vec![0u8; 0x30];
    vbt[..20].copy_from_slice(b"$VBT SKYLAKE        ");
    vbt[0x14..0x16].copy_from_slice(&100u16.to_le_bytes());
    vbt[0x16..0x18].copy_from_slice(&0x30u16.to_le_bytes());
    vbt[0x18..0x1A].copy_from_slice(&((0x30 + bdb.len()) as u16).to_le_bytes());
    vbt[0x1C..0x20].copy_from_slice(&0x30u32.to_le_bytes());
    vbt.extend_from_slice(&bdb);
    vbt
}

/// Blocks 40 and 27 saying panel type `panel_type`'s drive levels are
/// `nibble` (0: low voltage swing).
#[cfg(test)]
pub fn panel_blocks(panel_type: u8, nibble: u8) -> [(u8, Vec<u8>); 2] {
    let mut edp = alloc::vec![0u8; EDP_VSWING_PREEMPH + 8];
    let levels = 0x1111_1111_1111_1111u64 & !(0xF << (4 * u32::from(panel_type))) | u64::from(nibble) << (4 * u32::from(panel_type));
    edp[EDP_VSWING_PREEMPH..].copy_from_slice(&levels.to_le_bytes());
    [(BLOCK_LFP_OPTIONS, alloc::vec![panel_type, 0, 0, 0]), (BLOCK_EDP, edp)]
}

/// A child device with its lanes reversed.
#[cfg(test)]
pub fn reversed(mut child: [u8; 38]) -> [u8; 38] {
    child[CHILD_LANE_FLAGS] |= LANE_REVERSAL;
    child
}

/// A child device: its type, DVO port, DDC pin and HDMI level.
#[cfg(test)]
pub fn child(kind: u16, dvo_port: u8, ddc_pin: u8, hdmi_level: u8) -> [u8; 38] {
    let mut child = [0u8; 38];
    child[0..2].copy_from_slice(&0x0001u16.to_le_bytes());
    child[CHILD_TYPE..CHILD_TYPE + 2].copy_from_slice(&kind.to_le_bytes());
    child[CHILD_HDMI_LEVEL] = hdmi_level;
    child[CHILD_DVO_PORT] = dvo_port;
    child[CHILD_DDC_PIN] = ddc_pin;
    child
}
