//! WAV files' headers (K48): what `play` and `player` (K236) read. RIFF,
//! WAVE, its "fmt " chunk - PCM, 16 bits, one or two channels - and
//! where its "data" chunk's samples begin. The chunks before "data"
//! ("LIST" and others) are passed over.

/// What the header said: rate, channels, and the data's length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u8,
    /// The data chunk's length, in bytes.
    pub length: u64,
}

impl Format {
    /// Its length in milliseconds, rounded: 5512 frames at 22050 Hz are
    /// 249.97 ms, which is 250.
    pub fn milliseconds(&self) -> u64 {
        let frames = self.length / (2 * u64::from(self.channels));
        (frames * 1000 + u64::from(self.rate) / 2) / u64::from(self.rate.max(1))
    }
}

/// How far a header has been read: Some((format, where the samples
/// begin)) once the data chunk is found; None while more is needed;
/// Err for a file that is not one this can play.
pub fn header(bytes: &[u8]) -> Result<Option<(Format, usize)>, &'static str> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file");
    }
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut format: Option<(u32, u8)> = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (id, size) = (&bytes[at..at + 4], long(at + 4) as usize);
        let body = at + 8;
        if id == b"data" {
            let (rate, channels) = format.ok_or("no \"fmt \" chunk before the samples")?;
            return Ok(Some((Format { rate, channels, length: size as u64 }, body)));
        }
        if body + size > bytes.len() {
            return Ok(None); // the chunk is not all here yet
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("a \"fmt \" chunk too short");
            }
            // 1 is PCM; 0xFFFE (extensible) may be PCM too - not taken.
            if word(body) != 1 || word(body + 14) != 16 {
                return Err("only 16-bit PCM can be played");
            }
            let channels = word(body + 2);
            if !(1..=2).contains(&channels) {
                return Err("only one or two channels can be played");
            }
            format = Some((long(body + 4), channels as u8));
        }
        // Chunks are padded to an even length.
        at = body + size + (size & 1);
    }
    Ok(None)
}

