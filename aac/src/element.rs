//! A raw data block (ISO/IEC 14496-3, 4.4.2.1; 13818-7, 6.3): the
//! syntactic elements of 1024 samples, one after another until ID_END -
//! channels (SCE, LFE), channel pairs (CPE), SBR payloads in fill
//! elements (kept for `Stream`), and other fill and data elements
//! passed over. A coupling channel (CCE) or a program config element
//! (PCE) is refused for now, saying so.

use crate::bits::Bits;
use crate::ics::{self, Bands, Channel, Info, Tools};
use crate::Error;
use alloc::boxed::Box;
use alloc::vec::Vec;

const ID_SCE: u32 = 0;
const ID_CPE: u32 = 1;
const ID_CCE: u32 = 2;
const ID_LFE: u32 = 3;
const ID_DSE: u32 = 4;
const ID_PCE: u32 = 5;
const ID_FIL: u32 = 6;
const ID_END: u32 = 7;

/// More elements than any channel layout has (7.1 is 5): a block with
/// more is refused rather than read on.
pub const ELEMENTS_MAX: usize = 64;

/// Mid/side stereo in a pair (4.6.8.1): per band, or all bands.
#[derive(Clone, Debug, PartialEq)]
pub struct MidSide {
    /// 0 none, 1 per band (`used`), 2 every band.
    pub mode: u8,
    /// Per group, bit `sfb` set where the band is mid/side (51 bands at
    /// most: a u64 holds them).
    pub used: [u64; 8],
}

impl MidSide {
    pub fn used(&self, group: usize, sfb: usize) -> bool {
        self.used[group] >> sfb & 1 == 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Single { tag: u8, channel: Box<Channel> },
    Lfe { tag: u8, channel: Box<Channel> },
    /// The two channels of a pair; with a common window they share
    /// `left.info`, and mid/side (applied in step 2) may join them.
    Pair { tag: u8, common_window: bool, mid_side: MidSide, left: Box<Channel>, right: Box<Channel> },
    /// A fill element's SBR payload (HE-AAC), for the channel element
    /// before it: its bits after the 4-bit extension type, realigned;
    /// `crc` when it starts with SBR's 10-bit CRC.
    Sbr { crc: bool, data: Vec<u8> },
}

/// The elements of one raw data block, and the bits after it aligned to
/// a byte (as ADTS lays blocks out).
pub fn raw_data_block(b: &mut Bits, tools: &Tools, bands: &Bands) -> Result<Vec<Element>, Error> {
    let mut elements = Vec::new();
    for _ in 0..=ELEMENTS_MAX {
        let id = b.read(3);
        if b.over {
            return Err(Error::Truncated);
        }
        match id {
            ID_END => {
                b.align();
                return Ok(elements);
            }
            ID_SCE | ID_LFE => {
                let tag = b.read(4) as u8;
                let channel = ics::read_channel(b, tools, bands, None)?;
                if id == ID_LFE && channel.info.short() {
                    return Err(Error::Malformed("an LFE channel with short windows"));
                }
                elements.push(if id == ID_SCE { Element::Single { tag, channel } } else { Element::Lfe { tag, channel } });
            }
            ID_CPE => elements.push(read_pair(b, tools, bands)?),
            ID_DSE => {
                b.skip(4); // element_instance_tag
                let align = b.flag();
                let mut count = b.read(8) as usize;
                if count == 255 {
                    count += b.read(8) as usize;
                }
                if align {
                    b.align();
                }
                b.skip(8 * count);
            }
            ID_FIL => {
                let mut count = b.read(4) as usize;
                if count == 15 {
                    count += b.read(8) as usize;
                    count -= 1;
                }
                // An SBR payload is kept for `Stream` (HE-AAC); any other
                // extension payload is passed over.
                if count > 0 {
                    let kind = b.read(4) as u8;
                    if kind == crate::sbr::EXT_SBR_DATA || kind == crate::sbr::EXT_SBR_DATA_CRC {
                        let data = b.take(8 * count - 4);
                        elements.push(Element::Sbr { crc: kind == crate::sbr::EXT_SBR_DATA_CRC, data });
                    } else {
                        b.skip(8 * count - 4);
                    }
                }
            }
            ID_CCE => return Err(Error::Unsupported("a coupling channel element")),
            ID_PCE => return Err(Error::Unsupported("a program config element")),
            _ => unreachable!("three bits"),
        }
        if b.over {
            return Err(Error::Truncated);
        }
    }
    Err(Error::Malformed("more elements in a block than any layout has"))
}

fn read_pair(b: &mut Bits, tools: &Tools, bands: &Bands) -> Result<Element, Error> {
    let tag = b.read(4) as u8;
    let common_window = b.flag();
    let mut mid_side = MidSide { mode: 0, used: [0; 8] };
    let mut common: Option<Info> = None;
    if common_window {
        let info = ics::read_info(b, bands)?;
        mid_side.mode = b.read(2) as u8;
        match mid_side.mode {
            0 => {}
            1 => {
                for group in mid_side.used.iter_mut().take(usize::from(info.groups)) {
                    for sfb in 0..u32::from(info.max_sfb) {
                        *group |= u64::from(b.bit()) << sfb;
                    }
                }
            }
            2 => {
                let all = (1u64 << info.max_sfb) - 1; // max_sfb <= 51
                mid_side.used.iter_mut().take(usize::from(info.groups)).for_each(|g| *g = all);
            }
            _ => return Err(Error::Malformed("the reserved ms_mask_present 3")),
        }
        common = Some(info);
    }
    let left = ics::read_channel(b, tools, bands, common)?;
    let right = ics::read_channel(b, tools, bands, common)?;
    Ok(Element::Pair { tag, common_window, mid_side, left, right })
}
