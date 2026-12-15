//! Audio packets to samples (specification section 4.3): the mode and
//! block size, each channel's floor, the residues of each submap, the
//! inverse coupling, floor times residue, the inverse MDCT, and the
//! overlap-add of each block's first half with the last one's second.
//!
//! # Windows and overlap
//!
//! Blocks are long or short; each overlaps its neighbours by half of the
//! smaller of the two, with the window's slope centred on the quarter
//! points of each block (section 1.3.2). A packet's samples are those
//! from the centre of the last block to the centre of its own: a quarter
//! of each block, so nothing for the first packet. The window applied
//! is decided by the block sizes as they really are, the last block's
//! and this one's - as libvorbis does it - rather than by the flags a
//! long block carries for its neighbours, which agree with them in any
//! valid stream.
//!
//! The overlap is done when the next block arrives: the second half of
//! each block is kept as the transform gave it and windowed then, when
//! the size of the block after it is known.
//!
//! # Broken packets
//!
//! A packet that is not an audio packet, or whose mode or window flags
//! cannot be read, is an error and leaves the decoder as it was, as
//! libvorbis skips it. Past those first bits nothing is an error: a
//! packet that stops early is decoded as far as it goes (section 4.3.1).

use alloc::vec;
use alloc::vec::Vec;

use crate::bits::{ilog, Bits};
use crate::floor::{self, FloorData};
use crate::mdct::{self, Imdct};
use crate::residue::{self, Scratch};
use crate::setup::{Info, Setup};
use crate::Error;

/// The headers' result and everything audio packets need, with the
/// state carried from one block to the next.
pub struct Synthesis {
    info: Info,
    setup: Setup,
    imdct: [Imdct; 2],
    /// The window's slopes for the short and long block: blocksize/2
    /// samples each.
    slope: [Vec<f32>; 2],
    floors: Vec<FloorData>,
    /// Every channel's half block of spectrum, then (in `block`) of
    /// samples.
    spectrum: Vec<f32>,
    block: Vec<f32>,
    /// Every channel's second half of the last block (half a long block
    /// each), not yet windowed; and that block's size (0 before the
    /// first).
    previous: Vec<f32>,
    previous_n: usize,
    scratch: Scratch,
    work: Vec<(f32, f32)>,
    floor_scratch: Vec<f32>,
    vector_scratch: Vec<f32>,
    /// What the packets used, for the tests to check that the files
    /// reach every part of the decoder.
    #[cfg(test)]
    pub stats: Stats,
}

#[cfg(test)]
#[derive(Default, Debug, Clone)]
pub struct Stats {
    /// Short and long blocks; short after long and long after short.
    pub blocks: [u64; 2],
    pub switches: [u64; 2],
    /// Floors used of type 0 and 1, and unused.
    pub floors: [u64; 3],
    /// Residues decoded of type 0, 1, 2.
    pub residues: [u64; 3],
    pub coupled: u64,
}

impl Synthesis {
    pub fn new(info: Info, setup: Setup) -> Synthesis {
        let [n0, n1] = info.blocksize;
        let c = info.channels;
        let largest_dimensions = setup.codebooks.iter().map(|b| b.dimensions).max().unwrap_or(0);
        Synthesis {
            imdct: [Imdct::new(n0), Imdct::new(n1)],
            slope: [mdct::slope(n0 / 2), mdct::slope(n1 / 2)],
            floors: (0..c).map(|_| FloorData::new()).collect(),
            spectrum: vec![0.0; c * n1 / 2],
            block: vec![0.0; n1],
            previous: vec![0.0; c * n1 / 2],
            previous_n: 0,
            scratch: Scratch::default(),
            work: Vec::new(),
            floor_scratch: Vec::new(),
            vector_scratch: vec![0.0; largest_dimensions],
            #[cfg(test)]
            stats: Stats::default(),
            info,
            setup,
        }
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Decodes an audio packet, appending its samples, interleaved, to
    /// `out`. Returns the samples a channel appended.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<usize, Error> {
        let mut b = Bits::new(packet);
        let b = &mut b;
        match b.read(1) {
            Some(0) => {}
            Some(_) => return Err(Error::Corrupt("a header packet among the audio packets")),
            None => return Err(Error::Corrupt("an empty audio packet")),
        }
        let setup = &self.setup;
        let mode_bits = ilog(setup.modes.len() as u32 - 1);
        let mode = b.read(mode_bits).ok_or(Error::Corrupt("an audio packet too short for its mode"))? as usize;
        let mode = setup.modes.get(mode).ok_or(Error::Corrupt("an audio packet of a mode that is not there"))?;
        if mode.long {
            // The neighbours' window flags: read, as they must be there,
            // but the real neighbours decide the window (see above).
            b.read(1);
            if b.read(1).is_none() {
                return Err(Error::Corrupt("an audio packet too short for its window flags"));
            }
        }
        let n = self.info.blocksize[mode.long as usize];
        let half = n / 2;
        let channels = self.info.channels;
        let mapping = &setup.mappings[mode.mapping];

        // Floors.
        for ch in 0..channels {
            let (f, _) = mapping.submaps[mapping.mux[ch]];
            floor::decode(&setup.floors[f], &setup.codebooks, b, &mut self.floors[ch], &mut self.vector_scratch);
        }
        // Channels whose floor is unused have no residue, unless coupled
        // with one that has (section 4.3.3).
        let mut skip = [false; crate::setup::MAX_CHANNELS];
        for ch in 0..channels {
            skip[ch] = !self.floors[ch].used;
        }
        for &(m, a) in &mapping.coupling {
            if !skip[m] || !skip[a] {
                skip[m] = false;
                skip[a] = false;
            }
        }
        #[cfg(test)]
        {
            let st = &mut self.stats;
            st.blocks[mode.long as usize] += 1;
            if self.previous_n != 0 && self.previous_n != n {
                st.switches[mode.long as usize] += 1;
            }
            for ch in 0..channels {
                let (f, _) = mapping.submaps[mapping.mux[ch]];
                let kind = match setup.floors[f] {
                    crate::setup::Floor::Zero(_) => 0,
                    crate::setup::Floor::One(_) => 1,
                };
                st.floors[if self.floors[ch].used { kind } else { 2 }] += 1;
            }
            for (i, &(_, r)) in mapping.submaps.iter().enumerate() {
                if (0..channels).any(|ch| mapping.mux[ch] == i && !skip[ch]) {
                    st.residues[setup.residues[r].kind as usize] += 1;
                }
            }
            if !mapping.coupling.is_empty() {
                st.coupled += 1;
            }
        }
        // Residues, a submap at a time.
        let spectrum = &mut self.spectrum[..channels * half];
        spectrum.fill(0.0);
        let mut members = [0usize; crate::setup::MAX_CHANNELS];
        for (i, &(_, r)) in mapping.submaps.iter().enumerate() {
            let mut count = 0;
            for ch in 0..channels {
                if mapping.mux[ch] == i {
                    members[count] = ch;
                    count += 1;
                }
            }
            residue::decode(&setup.residues[r], &setup.codebooks, b, spectrum, half, &members[..count], &skip[..channels], &mut self.scratch);
        }
        // Inverse coupling, last step first (section 4.3.5).
        for &(m, a) in mapping.coupling.iter().rev() {
            for i in 0..half {
                let mag = spectrum[m * half + i];
                let ang = spectrum[a * half + i];
                let (new_m, new_a) = if mag > 0.0 {
                    if ang > 0.0 {
                        (mag, mag - ang)
                    } else {
                        (mag + ang, mag)
                    }
                } else if ang > 0.0 {
                    (mag, mag + ang)
                } else {
                    (mag - ang, mag)
                };
                spectrum[m * half + i] = new_m;
                spectrum[a * half + i] = new_a;
            }
        }
        // Floor times residue; an unused floor silences its channel.
        for ch in 0..channels {
            let v = &mut spectrum[ch * half..(ch + 1) * half];
            if self.floors[ch].used {
                let (f, _) = mapping.submaps[mapping.mux[ch]];
                floor::apply(&setup.floors[f], &self.floors[ch], v, &mut self.floor_scratch);
            } else {
                v.fill(0.0);
            }
        }

        // Inverse MDCT and overlap-add.
        let imdct = &self.imdct[mode.long as usize];
        let pn = self.previous_n;
        let frames = if pn == 0 { 0 } else { pn / 4 + n / 4 };
        let base = out.len();
        out.resize(base + frames * channels, 0.0);
        let slope_len = pn.min(n) / 2;
        let slope = if slope_len == self.info.blocksize[0] / 2 { &self.slope[0] } else { &self.slope[1] };
        let prev_half = self.info.blocksize[1] / 2;
        for ch in 0..channels {
            let block = &mut self.block[..n];
            imdct.inverse(&spectrum[ch * half..(ch + 1) * half], block, &mut self.work);
            let prev = &mut self.previous[ch * prev_half..ch * prev_half + prev_half];
            if pn > 0 {
                overlap(&prev[..pn / 2], block, pn, n, slope, &mut out[base..], ch, channels);
            }
            prev[..half].copy_from_slice(&block[half..n]);
        }
        self.previous_n = n;
        Ok(frames)
    }
}

/// Writes the samples from the centre of the last block (size `pn`,
/// second half `prev`) to the centre of this one (`block`, size `cn`) to
/// channel `ch` of `out`: pn/4 + cn/4 frames.
///
/// The two halves line up on their centres: index r of `prev` (its
/// centre at pn/4) is index l = r + cn/4 - pn/4 of `block` (centre at
/// cn/4). Over the slope, m = min(pn, cn)/2 samples about the centre,
/// the last block fades out and this one in; before it the last block
/// alone sounds (its window is 1 there) and after it this one alone.
#[allow(clippy::too_many_arguments)]
fn overlap(prev: &[f32], block: &[f32], pn: usize, cn: usize, slope: &[f32], out: &mut [f32], ch: usize, channels: usize) {
    let m = pn.min(cn) / 2;
    let frames = pn / 4 + cn / 4;
    // The slope's start, in the last block's half and in this block.
    let p0 = pn / 4 - m / 2;
    let c0 = cn / 4 - m / 2;
    for j in 0..frames {
        let v = if j < p0 {
            // Only the last block (this one's window is 0 here, or this
            // block has not begun: j + cn/4 - pn/4 < 0).
            prev[j]
        } else if j < p0 + m {
            let s = j - p0;
            prev[j] * slope[m - 1 - s] + block[c0 + s] * slope[s]
        } else {
            // Only this block.
            block[c0 + (j - p0)]
        };
        out[j * channels + ch] = if v.is_finite() { v } else { 0.0 };
    }
}
