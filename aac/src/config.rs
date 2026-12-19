//! AudioSpecificConfig (ISO/IEC 14496-3, 1.6.2.1) and its
//! GASpecificConfig (4.4.1): how an MP4 file (its `esds` box) or a
//! stream's setup says what the raw data blocks are, where an ADTS file
//! has its header. Read now so step 2's MP4 reading has it; only what
//! AAC-LC needs is kept.

use crate::bits::Bits;
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub object_type: u8,
    /// Index into `tables::RATES` (an explicit rate is refused: no band
    /// table goes with it).
    pub rate_index: u8,
    pub channels_config: u8,
}

/// The config in `data` (any bits after what is read - a backward-
/// compatible SBR signal, padding - are left alone).
pub fn read(data: &[u8]) -> Result<Config, Error> {
    let mut b = Bits::new(data);
    let object_type = object_type(&mut b);
    let rate_index = b.read(4) as u8;
    if rate_index == 0xF {
        b.skip(24);
    }
    let channels_config = b.read(4) as u8;
    if b.over {
        return Err(Error::Truncated);
    }
    match object_type {
        2 => {}
        5 | 29 => return Err(Error::Unsupported("HE-AAC (SBR/PS): only AAC-LC is decoded")),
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
    match channels_config {
        0 => Err(Error::Unsupported("channels laid out by a program config element")),
        1..=7 => Ok(Config { object_type, rate_index, channels_config }),
        _ => Err(Error::Malformed("a reserved channel configuration")),
    }
}

fn object_type(b: &mut Bits) -> u8 {
    match b.read(5) as u8 {
        31 => 32 + b.read(6) as u8,
        t => t,
    }
}
