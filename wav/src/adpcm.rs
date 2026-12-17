//! ADPCM blocks (K48's compressed WAVs): IMA ADPCM (format tag 0x11,
//! the IMA's "DVI ADPCM") and Microsoft ADPCM (tag 2), 4 bits a sample.
//!
//! Both store the samples in blocks of `block_align` bytes, each
//! starting over with a header per channel (the first sample, and the
//! predictor's state), so a block decodes alone: no state is carried
//! from one to the next. The arithmetic is the reference's, integer for
//! integer, so the samples are the ones every other decoder makes:
//! checked against SoX's (`tests.rs`, `testdata/`).
//!
//! The bytes are not trusted: any block, of any length, decodes to
//! something, and never panics or overflows.

/// IMA ADPCM's step sizes (the IMA's Recommended Practices, 1992): 89
/// steps, each about 1.1 times the last.
const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230,
    253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327,
    3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

/// How a code moves IMA's step index: down one for a small code, up
/// for a large one.
const IMA_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// The most channels a block is decoded for (`header` allows 8).
const CHANNELS: usize = 8;

/// One IMA code: the predictor and step index moved, the sample made.
fn ima_step(predictor: &mut i32, index: &mut i32, code: u8) -> i16 {
    let step = IMA_STEPS[*index as usize];
    // step/8 + step/4 + step/2 + step for the bits set - added as the
    // reference does, each shifted on its own (not (2c+1)*step/8, which
    // rounds otherwise).
    let mut difference = step >> 3;
    if code & 1 != 0 {
        difference += step >> 2;
    }
    if code & 2 != 0 {
        difference += step >> 1;
    }
    if code & 4 != 0 {
        difference += step;
    }
    *predictor = if code & 8 != 0 { *predictor - difference } else { *predictor + difference }.clamp(-32768, 32767);
    *index = (*index + IMA_INDEX[usize::from(code & 7)]).clamp(0, 88);
    *predictor as i16
}

/// The frames a cut-off IMA block of `length` bytes holds: its header's
/// sample and 8 for each whole group of 4 bytes a channel. 0 without a
/// whole header.
pub fn ima_frames(length: usize, channels: usize) -> usize {
    let header = 4 * channels;
    if length < header {
        return 0;
    }
    1 + 8 * ((length - header) / (4 * channels))
}

/// An IMA ADPCM block decoded: at most `frames` frames of `channels`
/// samples, interleaved, appended to `out` as 16-bit little-endian.
/// Each channel's header is its first sample (i16), its step index and a
/// reserved byte; then the codes, 4 bytes (8 codes, the low nibble
/// first) of each channel in turn. Returns the frames made.
pub fn ima_block(block: &[u8], channels: usize, frames: usize, out: &mut alloc::vec::Vec<u8>) -> usize {
    let channels = channels.clamp(1, CHANNELS);
    let frames = frames.min(ima_frames(block.len(), channels));
    if frames == 0 {
        return 0;
    }
    let mut predictor = [0i32; CHANNELS];
    let mut index = [0i32; CHANNELS];
    let mut samples = alloc::vec![0i16; frames * channels];
    for c in 0..channels {
        predictor[c] = i32::from(i16::from_le_bytes([block[4 * c], block[4 * c + 1]]));
        // An index past the table is a damaged block: SoX starts it at
        // 0 (and warns), and so does this.
        index[c] = match block[4 * c + 2] {
            i @ 0..=88 => i32::from(i),
            _ => 0,
        };
        samples[c] = predictor[c] as i16;
    }
    let header = 4 * channels;
    for c in 0..channels {
        for frame in 1..frames {
            let group = (frame - 1) / 8;
            let k = (frame - 1) % 8;
            let byte = block[header + group * 4 * channels + 4 * c + k / 2];
            let code = if k % 2 == 0 { byte & 0x0F } else { byte >> 4 };
            samples[frame * channels + c] = ima_step(&mut predictor[c], &mut index[c], code);
        }
    }
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    frames
}

/// Microsoft ADPCM's step adaptation: the step times this, over 256,
/// for each code (as a 4-bit two's complement number, 8 being -8).
const MS_ADAPT: [i64; 16] = [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];

/// The predictor coefficients every MS ADPCM file has first (its
/// "fmt " chunk lists them; a file may add more).
pub const MS_COEFFICIENTS: [[i16; 2]; 7] = [[256, 0], [512, -256], [0, 0], [192, 64], [240, 0], [460, -208], [392, -232]];

/// The most coefficient pairs a file may list (`header`): 7 in every
/// file seen, the 7 standard ones; room for a few more of its own.
pub const MS_COEFFICIENTS_MAX: usize = 32;

/// A step past this is held there. The step grows by up to 3 times a
/// code; in a damaged file it could go past 2^31, where SoX's `int`
/// overflows. A step this big saturates every sample but a 0 code's
/// anyway.
const MS_STEP_MOST: i64 = 1 << 24;

/// The frames a cut-off MS block of `length` bytes holds: its header's
/// two and one for each code a channel. 0 without a whole header.
pub fn ms_frames(length: usize, channels: usize) -> usize {
    let header = 7 * channels;
    if length < header {
        return 0;
    }
    2 + 2 * (length - header) / channels
}

/// A Microsoft ADPCM block decoded: at most `frames` frames, as
/// `ima_block` appends them. The header is each channel's coefficient
/// index (a byte), its step (i16), its newest sample (i16) and the one
/// before it (i16), each field for all channels in turn; the older is
/// the block's first frame. Then a code a nibble, the high one first,
/// the channels taking turns. `coefficients`: the file's pairs; an index
/// past them uses the first, as SoX does.
pub fn ms_block(block: &[u8], channels: usize, coefficients: &[[i16; 2]], frames: usize, out: &mut alloc::vec::Vec<u8>) -> usize {
    let channels = channels.clamp(1, CHANNELS);
    let frames = frames.min(ms_frames(block.len(), channels));
    if frames == 0 {
        return 0;
    }
    let word = |at: usize| i64::from(i16::from_le_bytes([block[at], block[at + 1]]));
    let mut coefficient = [[0i64; 2]; CHANNELS];
    let mut step = [0i64; CHANNELS];
    let mut newer = [0i64; CHANNELS];
    let mut older = [0i64; CHANNELS];
    let mut samples = alloc::vec![0i16; frames * channels];
    for c in 0..channels {
        let pair = coefficients.get(usize::from(block[c])).or(coefficients.first()).copied().unwrap_or([0, 0]);
        coefficient[c] = [i64::from(pair[0]), i64::from(pair[1])];
        step[c] = word(channels + 2 * c);
        newer[c] = word(3 * channels + 2 * c);
        older[c] = word(5 * channels + 2 * c);
        samples[c] = older[c] as i16;
        if frames > 1 {
            samples[channels + c] = newer[c] as i16;
        }
    }
    let header = 7 * channels;
    for n in 0..(frames.saturating_sub(2)) * channels {
        let byte = block[header + n / 2];
        let code = if n % 2 == 0 { byte >> 4 } else { byte & 0x0F };
        let c = n % channels;
        let frame = 2 + n / channels;
        // The prediction from the two samples before, then the code
        // times the step before it adapts.
        let predicted = (newer[c] * coefficient[c][0] + older[c] * coefficient[c][1]) >> 8;
        let signed = i64::from(code) - (i64::from(code & 8) << 1);
        let sample = (signed * step[c] + predicted).clamp(-32768, 32767);
        step[c] = ((MS_ADAPT[usize::from(code)] * step[c]) >> 8).clamp(16, MS_STEP_MOST);
        older[c] = newer[c];
        newer[c] = sample;
        samples[frame * channels + c] = sample as i16;
    }
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    frames
}
