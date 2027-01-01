//! ADTS (ISO/IEC 14496-3, 1.A.2; 13818-7, 6.2): the framing of a raw
//! `.aac` file - each frame a 7-byte header (9 with a CRC), saying the
//! profile, the rate, the channels and the frame's whole length, then
//! one to four raw data blocks of 1024 samples each.

use crate::bits::Bits;
use crate::Error;

/// The header's length without, and with, its CRC.
pub const HEADER: usize = 7;
pub const HEADER_CRC: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Header {
    /// 1 = MPEG-2 AAC, 0 = MPEG-4: the same syntax for AAC-LC.
    pub mpeg2: bool,
    /// A CRC follows the header (it is read, not checked: step 1).
    pub crc: bool,
    /// The audio object type: 1 Main, 2 LC, 3 SSR, 4 LTP (profile + 1).
    pub object_type: u8,
    /// Index into `tables::RATES`.
    pub rate_index: u8,
    /// 1-7 (table 1.19: 1 mono, 2 stereo, ... 7 the 7.1 layout).
    pub channels_config: u8,
    /// The whole frame's length in bytes, the header included.
    pub frame_length: usize,
    /// Raw data blocks in the frame (1-4).
    pub blocks: u8,
}

impl Header {
    /// The header at the start of `data`. Only the header's own
    /// validity is checked here, and what this decoder does: AAC-LC, a
    /// rate of 8-96 kHz, a channel layout given by number (0 would need
    /// a program config element, not read yet), a frame at least as
    /// long as its header.
    pub fn read(data: &[u8]) -> Result<Header, Error> {
        if data.len() < HEADER {
            return Err(Error::Truncated);
        }
        let mut b = Bits::new(&data[..HEADER]);
        if b.read(12) != 0xFFF {
            return Err(Error::NotAdts);
        }
        let mpeg2 = b.flag();
        if b.read(2) != 0 {
            return Err(Error::NotAdts); // layer: always 0 for AAC
        }
        let crc = !b.flag();
        let object_type = b.read(2) as u8 + 1;
        let rate_index = b.read(4) as u8;
        b.skip(1); // private bit
        let channels_config = b.read(3) as u8;
        b.skip(4); // original/copy, home, the two copyright bits
        let frame_length = b.read(13) as usize;
        b.skip(11); // buffer fullness
        let blocks = b.read(2) as u8 + 1;
        if object_type != 2 {
            return Err(Error::Unsupported(match object_type {
                1 => "AAC Main profile (only AAC-LC is decoded)",
                3 => "AAC SSR profile (only AAC-LC is decoded)",
                _ => "AAC LTP profile (only AAC-LC is decoded)",
            }));
        }
        if usize::from(rate_index) >= crate::tables::RATES.len() {
            return Err(Error::Malformed("a reserved sampling rate index"));
        }
        if channels_config == 0 {
            return Err(Error::Unsupported("channels laid out by a program config element"));
        }
        let header = Header { mpeg2, crc, object_type, rate_index, channels_config, frame_length, blocks };
        if frame_length < header.length() {
            return Err(Error::Malformed("an ADTS frame shorter than its header"));
        }
        Ok(header)
    }

    /// The header's own length.
    pub fn length(&self) -> usize {
        // With a CRC and several blocks, the header's CRC part also holds
        // each later block's position (16 bits each, 1.A.3.2.3).
        match (self.crc, self.blocks) {
            (false, _) => HEADER,
            (true, 1) => HEADER_CRC,
            (true, n) => HEADER_CRC + 2 * (usize::from(n) - 1),
        }
    }

    pub fn rate(&self) -> u32 {
        crate::tables::RATES[usize::from(self.rate_index)]
    }
}

/// The frame at the start of `data`: its header and its bytes (the
/// header included). `data` may hold more frames after it.
pub fn frame(data: &[u8]) -> Result<(Header, &[u8]), Error> {
    let header = Header::read(data)?;
    let bytes = data.get(..header.frame_length).ok_or(Error::Truncated)?;
    Ok((header, bytes))
}

/// Where the next ADTS header plausibly starts in `data` (a sync word
/// whose header reads, and - if the bytes are there - followed by
/// another at its frame's end): for junk or a tag before the first
/// frame.
pub fn sync(data: &[u8]) -> Option<usize> {
    (0..data.len().saturating_sub(1)).find(|&at| {
        data[at] == 0xFF
            && data[at + 1] & 0xF6 == 0xF0
            && match Header::read(&data[at..]) {
                Ok(h) => match data.get(at + h.frame_length..at + h.frame_length + 2) {
                    Some(next) => next[0] == 0xFF && next[1] & 0xF6 == 0xF0,
                    None => true,
                },
                Err(_) => false,
            }
    })
}
