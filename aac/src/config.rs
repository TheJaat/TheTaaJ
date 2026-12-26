//! AudioSpecificConfig (ISO/IEC 14496-3, 1.6.2.1) and its
//! GASpecificConfig (4.4.1): how an MP4 file (its `esds` box) or a
//! stream's setup says what the raw data blocks are, where an ADTS file
//! has its header. AAC-LC, and HE-AAC (m8-small-1): SBR and PS signalled
//! explicitly (object type 5 or 29 before the core's), or backward-
//! compatibly (the sync extensions after the GASpecificConfig); a
//! config that says neither may still carry SBR, found in the frames
//! (implicit signalling, as ADTS always is).

use crate::bits::Bits;
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub object_type: u8,
    /// Index into `tables::RATES` (an explicit rate is refused: no band
    /// table goes with it).
    pub rate_index: u8,
    pub channels_config: u8,
    /// SBR signalled (the output at twice the core's rate), and PS.
    pub sbr: bool,
    pub ps: bool,
}

impl Config {
    /// AAC-LC at a rate index and channel configuration, nothing
    /// signalled beyond it.
    pub fn lc(rate_index: u8, channels_config: u8) -> Config {
        Config { object_type: 2, rate_index, channels_config, sbr: false, ps: false }
    }
}

/// The config in `data` (any bits after what is read - a backward-
/// compatible SBR signal, padding - are left alone).
pub fn read(data: &[u8]) -> Result<Config, Error> {
    let mut b = Bits::new(data);
    let mut object_type = object_type(&mut b);
    let rate_index = b.read(4) as u8;
    if rate_index == 0xF {
        b.skip(24);
    }
    let channels_config = b.read(4) as u8;
    let (mut sbr, mut ps) = (false, false);
    if object_type == 5 || object_type == 29 {
        // Explicit SBR: the output rate (not kept: SBR's is always twice
        // the core's here), then the core's object type.
        sbr = true;
        ps = object_type == 29;
        if b.read(4) == 0xF {
            b.skip(24);
        }
        object_type = self::object_type(&mut b);
    }
    if b.over {
        return Err(Error::Truncated);
    }
    match object_type {
        2 => {}
        5 | 29 => return Err(Error::Malformed("SBR signalled as its own core")),
        1 => return Err(Error::Unsupported("AAC Main profile (only AAC-LC is decoded)")),
        3 => return Err(Error::Unsupported("AAC SSR profile (only AAC-LC is decoded)")),
        4 => return Err(Error::Unsupported("AAC LTP profile (only AAC-LC is decoded)")),
        _ => return Err(Error::Unsupported("an MPEG-4 audio object type other than AAC-LC")),
    }
    if rate_index == 0xF {
        return Err(Error::Unsupported("an explicit sampling rate (no scalefactor bands for it)"));
    }
    if usize::from(rate_index) >= crate::tables::RATES.len() {
        return Err(Error::Malformed("a reserved sampling rate index"));
    }
    // GASpecificConfig.
    if b.flag() {
        return Err(Error::Unsupported("960-sample frames (frameLengthFlag)"));
    }
    if b.flag() {
        b.skip(14); // dependsOnCoreCoder: coreCoderDelay
    }
    let extension = b.flag();
    if b.over {
        return Err(Error::Truncated);
    }
    if extension {
        // Only the error-resilient object types (17 and up) may set it.
        return Err(Error::Malformed("the extension flag set for AAC-LC"));
    }
    if !sbr && b.left() >= 16 {
        // Backward-compatible signalling: sync extension 0x2B7, the
        // extension's object type 5 and its flag, then maybe 0x548 and
        // PS's flag. Anything else after the config is left alone.
        let mut ext = b.clone();
        if ext.read(11) == 0x2B7 && self::object_type(&mut ext) == 5 && ext.flag() {
            sbr = true;
            if ext.read(4) == 0xF {
                ext.skip(24);
            }
            if ext.left() >= 12 && ext.read(11) == 0x548 {
                ps = ext.flag();
            }
            if ext.over {
                sbr = false;
                ps = false;
            }
        }
    }
    match channels_config {
        0 => Err(Error::Unsupported("channels laid out by a program config element")),
        1..=7 => Ok(Config { object_type, rate_index, channels_config, sbr, ps }),
        _ => Err(Error::Malformed("a reserved channel configuration")),
    }
}

fn object_type(b: &mut Bits) -> u8 {
    match b.read(5) as u8 {
        31 => 32 + b.read(6) as u8,
        t => t,
    }
}
