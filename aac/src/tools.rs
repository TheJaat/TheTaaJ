//! The spectral tools between dequantizing and the filterbank, in the
//! standard's order (ISO/IEC 14496-3, 4.6.13, 4.6.8.1, 4.6.8.2, 4.6.9):
//! perceptual noise substitution fills the noise bands, mid/side stereo
//! turns a pair's mid and side into left and right, intensity stereo
//! makes the right channel's intensity bands from the left's, and TNS
//! filters each window's spectrum.
//!
//! Every band and line index here comes from the band tables and from
//! counts step 1 already checked (max_sfb against the window's bands,
//! filter orders against AAC-LC's most); the TNS ranges are clamped to
//! them again, so a frame cannot make these index out of the spectrum.

use crate::element::MidSide;
use crate::ics::{Bands, Channel, Info, BANDS_MAX, INTENSITY_HCB, INTENSITY_HCB2, NOISE_HCB, TNS_ORDER_LONG};
use crate::maths;

/// The noise source: a linear congruential generator (Numerical
/// Recipes' constants), the same sequence on every machine - a stream
/// decodes to the same samples each time. Its values are whole numbers
/// spread over i32's range; each band is scaled to its energy after.
#[derive(Clone, Copy, Debug)]
pub struct Noise(pub u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 as i32 as f32
    }
}

/// The lines of window `w`'s band `sfb` in the 1024-line spectrum.
fn lines(bands: &Bands, info: &Info, w: usize, sfb: usize) -> core::ops::Range<usize> {
    let (start, end) = bands.range(info, sfb);
    let base = if info.short() { w * 128 } else { 0 };
    base + start..base + end
}

/// Each window of each group, with its group: (group, window).
fn windows(info: &Info) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut w = 0;
    (0..usize::from(info.groups)).flat_map(move |g| {
        let first = w;
        w += usize::from(info.group_lengths[g]);
        (first..w).map(move |win| (g, win))
    })
}

/// One window's noise band: random values, then scaled so the band's
/// energy is 2^(nrg / 2) (4.6.13.3: the scale 2^(nrg / 4) over the
/// values' root energy).
fn noise_band(spec: &mut [f32], energy_sf: i32, noise: &mut Noise) {
    let mut energy = 0.0f64;
    for v in spec.iter_mut() {
        *v = noise.next();
        energy += f64::from(*v) * f64::from(*v);
    }
    let root = maths::sqrt(energy);
    let scale = if root > 0.0 { (f64::from(maths::pow2_quarter(energy_sf)) / root) as f32 } else { 0.0 };
    for v in spec.iter_mut() {
        *v *= scale;
    }
}

/// Perceptual noise substitution (4.6.13) in one channel, or in a pair:
/// where mid/side is on for a band both channels code as noise, the
/// right channel's noise is the left's own (4.6.13.3: correlated), each
/// at its own energy.
pub fn noise(bands: &Bands, left: &mut Channel, right: Option<(&mut Channel, &MidSide)>, noise: &mut Noise) {
    let info = left.info;
    // The generator's state at each of the left's noise bands, by
    // window: what a correlated right band replays.
    let mut at = [[None::<Noise>; BANDS_MAX]; 8];
    for (g, w) in windows(&info) {
        for sfb in 0..usize::from(info.max_sfb) {
            if left.codebooks[g][sfb] == NOISE_HCB {
                at[w][sfb] = Some(*noise);
                let range = lines(bands, &info, w, sfb);
                noise_band(&mut left.coefficients[range], left.scalefactors[g][sfb], noise);
            }
        }
    }
    let Some((right, mid_side)) = right else { return };
    let info = right.info;
    for (g, w) in windows(&info) {
        for sfb in 0..usize::from(info.max_sfb) {
            if right.codebooks[g][sfb] != NOISE_HCB {
                continue;
            }
            let range = lines(bands, &info, w, sfb);
            match at[w][sfb] {
                Some(mut same) if mid_side.mode != 0 && mid_side.used(g, sfb) => noise_band(&mut right.coefficients[range], right.scalefactors[g][sfb], &mut same),
                _ => noise_band(&mut right.coefficients[range], right.scalefactors[g][sfb], noise),
            }
        }
    }
}

fn intensity_or_noise(codebook: u8) -> bool {
    matches!(codebook, NOISE_HCB | INTENSITY_HCB | INTENSITY_HCB2)
}

/// Mid/side stereo (4.6.8.1): in each band marked, left = mid + side,
/// right = mid - side - except where either channel codes the band as
/// noise or intensity, which mid/side leaves alone (4.6.8.1.3; the
/// noise bands were filled before, already as left and right).
pub fn mid_side(bands: &Bands, mid_side: &MidSide, left: &mut Channel, right: &mut Channel) {
    if mid_side.mode == 0 {
        return;
    }
    let info = left.info;
    for (g, w) in windows(&info) {
        for sfb in 0..usize::from(info.max_sfb) {
            if !mid_side.used(g, sfb) || intensity_or_noise(left.codebooks[g][sfb]) || intensity_or_noise(right.codebooks[g][sfb]) {
                continue;
            }
            for k in lines(bands, &info, w, sfb) {
                let (m, s) = (left.coefficients[k], right.coefficients[k]);
                left.coefficients[k] = m + s;
                right.coefficients[k] = m - s;
            }
        }
    }
}

/// Intensity stereo (4.6.8.2): the right channel's intensity bands are
/// the left's, scaled by 2^(-position / 4); in phase for codebook 15,
/// out of phase for 14 - and the other way where mid/side is marked
/// per band and on (the standard's invert_intensity).
pub fn intensity(bands: &Bands, mid_side: &MidSide, left: &Channel, right: &mut Channel) {
    let info = right.info;
    for (g, w) in windows(&info) {
        for sfb in 0..usize::from(info.max_sfb) {
            let codebook = right.codebooks[g][sfb];
            if codebook != INTENSITY_HCB && codebook != INTENSITY_HCB2 {
                continue;
            }
            let inverted = mid_side.mode == 1 && mid_side.used(g, sfb);
            let negative = (codebook == INTENSITY_HCB2) != inverted;
            let scale = maths::pow2_quarter(right.scalefactors[g][sfb].saturating_neg());
            let scale = if negative { -scale } else { scale };
            for k in lines(bands, &info, w, sfb) {
                right.coefficients[k] = left.coefficients[k] * scale;
            }
        }
    }
}

/// TNS's highest band, by rate (table 4.155, AAC-LC): long, short.
const TNS_MAX_BANDS: [(u8, u8); 12] = [(31, 9), (31, 9), (34, 10), (40, 14), (42, 14), (51, 14), (46, 14), (46, 14), (42, 14), (42, 14), (42, 14), (39, 14)];

/// A filter's coefficients, as coded, to its LPC polynomial a[0..=order]
/// (4.6.9.3): each coefficient sign-extended from its `bits`, mapped by
/// the arcsine quantizer of `resolution` (3 or 4) bits to a reflection
/// coefficient, then the step-up recursion to the direct form.
pub fn lpc(coefs: &[u8], resolution: u8, bits: u8) -> [f32; TNS_ORDER_LONG as usize + 1] {
    let mut a = [0.0f32; TNS_ORDER_LONG as usize + 1];
    a[0] = 1.0;
    // Step 1 reads only 3- or 4-bit resolutions and 2- to 4-bit
    // coefficients; anything else would be a caller's mistake, and gets
    // the filter that changes nothing rather than a shift out of range.
    if !(3..=4).contains(&resolution) || !(2..=resolution).contains(&bits) {
        return a;
    }
    let half = f64::from(1u32 << (resolution - 1));
    let (iqfac, iqfac_m) = ((half - 0.5) / (maths::PI / 2.0), (half + 0.5) / (maths::PI / 2.0));
    let mut b = a;
    for (m, &c) in coefs.iter().take(TNS_ORDER_LONG as usize).enumerate().map(|(i, c)| (i + 1, c)) {
        let sign_bit = 1i32 << (bits - 1);
        let v = i32::from(c) & ((1 << bits) - 1);
        let v = if v & sign_bit != 0 { v - (1 << bits) } else { v };
        let k = maths::sin(f64::from(v) / if v >= 0 { iqfac } else { iqfac_m }) as f32;
        for i in 1..m {
            b[i] = a[i] + k * a[m - i];
        }
        a[1..m].copy_from_slice(&b[1..m]);
        a[m] = k;
    }
    a
}

/// The all-pole filter over `size` lines from `at`, stepping by `step`
/// (+1 upward, -1 downward): y[n] = x[n] - sum a[j] y[n - j].
fn all_pole(spec: &mut [f32], at: usize, size: usize, downward: bool, a: &[f32], order: usize) {
    let mut state = [0.0f32; TNS_ORDER_LONG as usize];
    for i in 0..size {
        let k = if downward { at - i } else { at + i };
        let mut y = spec[k];
        for j in 0..order {
            y -= state[j] * a[j + 1];
        }
        state.copy_within(0..order.saturating_sub(1), 1);
        if order > 0 {
            state[0] = y;
        }
        spec[k] = y;
    }
}

/// TNS (4.6.9) on one channel: each window's filters, from the top band
/// down, over the bands they cover (bounded by the rate's TNS bands and
/// max_sfb).
pub fn tns(bands: &Bands, rate_index: u8, channel: &mut Channel) {
    let Some(data) = channel.tns else { return };
    let info = channel.info;
    let (long_max, short_max) = TNS_MAX_BANDS.get(usize::from(rate_index)).copied().unwrap_or((0, 0));
    let (windows, table, most) = if info.short() { (8, bands.short, short_max) } else { (1, bands.long, long_max) };
    let offset = |sfb: usize| if sfb == 0 { 0 } else { usize::from(table[sfb - 1]) };
    let limit = usize::from(most).min(usize::from(info.max_sfb)).min(table.len());
    for w in 0..windows {
        let base = if info.short() { w * 128 } else { 0 };
        let mut bottom = table.len();
        for filter in data.filters[w].iter().take(usize::from(data.counts[w])) {
            let top = bottom;
            bottom = top.saturating_sub(usize::from(filter.length));
            let order = usize::from(filter.order).min(TNS_ORDER_LONG as usize);
            if order == 0 {
                continue;
            }
            let a = lpc(&filter.coefs[..order], data.coef_res[w] + 3, filter.coef_bits);
            let start = offset(bottom.min(limit));
            let end = offset(top.min(limit));
            if end <= start {
                continue;
            }
            let size = end - start;
            let at = if filter.downward { base + end - 1 } else { base + start };
            all_pole(&mut channel.coefficients, at, size, filter.downward, &a, order);
        }
    }
}
