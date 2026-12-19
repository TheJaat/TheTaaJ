//! Step 2's host tests: the inverse MDCT against the standard's formula,
//! the windows' power sums, TNS on an impulse, mid/side both ways, the
//! filterbank's perfect reconstruction through every window sequence
//! and shape switch, a whole stream's tone at the frequency it was
//! coded at, and the stream decoder on cut, changed and made-up frames.

use super::*;
use crate::element::MidSide;
use crate::filterbank::{rising, Filterbank, Imdct, KBD, SINE};
use crate::ics::{Bands, Info, LONG_START, LONG_STOP, NOISE_HCB};
use crate::{tools, Stream};
use std::f64::consts::PI;

/// The standard's inverse MDCT, term by term, in f64.
fn imdct_reference(x: &[f32]) -> Vec<f64> {
    let n = 2 * x.len();
    let n0 = (n as f64 / 2.0 + 1.0) / 2.0;
    (0..n)
        .map(|i| {
            2.0 / n as f64 * x.iter().enumerate().map(|(k, &v)| f64::from(v) * (2.0 * PI / n as f64 * (i as f64 + n0) * (k as f64 + 0.5)).cos()).sum::<f64>()
        })
        .collect()
}

#[test]
fn the_fast_imdct_is_the_standards_formula_at_both_sizes() {
    let mut rng = Rng(7);
    for n in [2048usize, 256] {
        let mut t = Imdct::new(n);
        for _ in 0..3 {
            let x: Vec<f32> = (0..n / 2).map(|_| (rng.below(20001) as f32 - 10000.0) / 10.0).collect();
            let mut out = std::vec![0.0f32; n];
            t.run(&x, &mut out);
            let want = imdct_reference(&x);
            let peak = want.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            for (i, (&got, &w)) in out.iter().zip(&want).enumerate() {
                assert!((f64::from(got) - w).abs() <= 2e-5 * peak, "n {n} line {i}: {got} against {w}");
            }
        }
    }
}

#[test]
fn every_window_meets_the_princen_bradley_condition() {
    for shape in [SINE, KBD] {
        for n in [2048usize, 256] {
            let w = rising(shape, n);
            assert_eq!(w.len(), n / 2);
            // The full window is w then w backwards: w[i]^2 + w[i + N/2]^2
            // = w[i]^2 + w[N/2 - 1 - i]^2.
            for i in 0..n / 2 {
                let sum = w[i] * w[i] + w[n / 2 - 1 - i] * w[n / 2 - 1 - i];
                assert!((sum - 1.0).abs() < 2e-6, "shape {shape} n {n} at {i}: {sum}");
            }
            assert!(w.windows(2).all(|p| p[0] <= p[1]) && w[0] < w[n / 2 - 1], "rises");
        }
    }
    // KBD's alpha (4 long, 6 short) makes it narrower than the sine:
    // lower at its start.
    assert!(rising(KBD, 2048)[10] < rising(SINE, 2048)[10]);
    assert!(rising(KBD, 256)[2] < rising(SINE, 256)[2]);
}

fn info(window_sequence: u8, window_shape: u8) -> Info {
    let short = window_sequence == EIGHT_SHORT;
    Info { window_sequence, window_shape, max_sfb: 0, group_lengths: if short { [1; 8] } else { [1, 0, 0, 0, 0, 0, 0, 0] }, groups: if short { 8 } else { 1 } }
}

/// The analysis window of a long frame, full length, as the encoder
/// uses it: the filterbank's own windows (4.6.11.3.3).
fn long_window(seq: u8, shape: u8, previous: u8) -> Vec<f64> {
    let lw = |s: u8| rising(s, 2048);
    let sw = |s: u8| rising(s, 256);
    let mut w = std::vec![0.0f64; 2048];
    if seq == LONG_STOP {
        let s = sw(previous);
        for i in 0..128 {
            w[448 + i] = f64::from(s[i]);
        }
        w[576..1024].fill(1.0);
    } else {
        let l = lw(previous);
        for i in 0..1024 {
            w[i] = f64::from(l[i]);
        }
    }
    if seq == LONG_START {
        let s = sw(shape);
        w[1024..1472].fill(1.0);
        for i in 0..128 {
            w[1472 + i] = f64::from(s[127 - i]);
        }
    } else {
        let l = lw(shape);
        for i in 0..1024 {
            w[1024 + i] = f64::from(l[1023 - i]);
        }
    }
    w
}

/// A forward MDCT of `z` (N samples, windowed), scaled so that the
/// standard's inverse with the same windows overlap-adds back to the
/// signal.
fn mdct(z: &[f64]) -> Vec<f32> {
    let n = z.len();
    let n0 = (n as f64 / 2.0 + 1.0) / 2.0;
    (0..n / 2).map(|k| (2.0 * z.iter().enumerate().map(|(i, v)| v * (2.0 * PI / n as f64 * (i as f64 + n0) * (k as f64 + 0.5)).cos()).sum::<f64>()) as f32).collect()
}

#[test]
fn the_filterbank_reconstructs_through_every_sequence_and_shape_switch() {
    // Frame f covers input [1024 f, 1024 f + 2048); its output is the
    // input's [1024 (f - 1), 1024 f) once the previous frame overlaps.
    let frames = [(ONLY_LONG, SINE), (LONG_START, KBD), (EIGHT_SHORT, KBD), (EIGHT_SHORT, SINE), (LONG_STOP, SINE), (ONLY_LONG, KBD), (LONG_START, SINE), (EIGHT_SHORT, KBD), (LONG_STOP, KBD), (ONLY_LONG, SINE)];
    let mut rng = Rng(31);
    let x: Vec<f64> = (0..1024 * (frames.len() + 1)).map(|_| rng.below(20001) as f64 - 10000.0).collect();
    let mut fb = Filterbank::new();
    let mut overlap = [0.0f32; 1024];
    let mut out = [0.0f32; 1024];
    let mut previous = SINE;
    for (f, &(seq, shape)) in frames.iter().enumerate() {
        let seg = &x[1024 * f..1024 * f + 2048];
        let mut spec = [0.0f32; 1024];
        if seq == EIGHT_SHORT {
            for w in 0..8 {
                let left = rising(if w == 0 { previous } else { shape }, 256);
                let right = rising(shape, 256);
                let at = 448 + 128 * w;
                let z: Vec<f64> = (0..256).map(|i| seg[at + i] * f64::from(if i < 128 { left[i] } else { right[255 - i] })).collect();
                spec[w * 128..w * 128 + 128].copy_from_slice(&mdct(&z));
            }
        } else {
            let win = long_window(seq, shape, previous);
            let z: Vec<f64> = seg.iter().zip(&win).map(|(a, b)| a * b).collect();
            spec.copy_from_slice(&mdct(&z));
        }
        fb.frame(&info(seq, shape), previous, &spec, &mut overlap, &mut out);
        previous = shape;
        if f > 0 {
            for i in 0..1024 {
                let want = x[1024 * f + i];
                assert!((f64::from(out[i]) - want).abs() < 0.05, "frame {f} ({seq}, shape {shape}) sample {i}: {} against {want}", out[i]);
            }
        }
    }
}

#[test]
fn tns_filters_an_impulse_by_its_all_pole_response() {
    // One reflection coefficient: 4-bit resolution, coded 3, gives
    // k = sin(3 / (7.5 / (pi/2))), a = [1, k]; the impulse response of
    // 1 / (1 + k z^-1) is (-k)^n.
    let a = tools::lpc(&[3], 4, 4);
    let k = (3.0f64 / (7.5 / (PI / 2.0))).sin() as f32;
    assert!((a[0] - 1.0).abs() < 1e-7 && (a[1] - k).abs() < 1e-6 && a[2..].iter().all(|&v| v == 0.0));
    // Negative values use the other step: coded 0b1101 = -3 in 4 bits.
    let neg = tools::lpc(&[0b1101], 4, 4)[1];
    assert!((neg - -(3.0f64 / (8.5 / (PI / 2.0))).sin() as f32).abs() < 1e-6);
    // A second order: the step-up recursion, a1 = k1 + k2 k1, a2 = k2.
    let k1 = (2.0f64 / (3.5 / (PI / 2.0))).sin() as f32;
    let k2 = -(1.0f64 / (4.5 / (PI / 2.0))).sin() as f32;
    let two = tools::lpc(&[2, 0b111], 3, 3);
    assert!((two[1] - (k1 + k2 * k1)).abs() < 1e-6 && (two[2] - k2).abs() < 1e-6);

    // Through a channel: a filter over all bands of a 44.1 kHz long
    // window, on an impulse at TNS's lowest line, upward; then downward
    // from the top.
    let (long, short) = tables::bands(4).unwrap();
    let bands = Bands { long, short };
    for downward in [false, true] {
        let mut ch = blank_channel(ONLY_LONG, long.len() as u8);
        let mut tns = ics::Tns { coef_res: [1; 8], filters: Default::default(), counts: [0; 8] };
        tns.counts[0] = 1;
        tns.filters[0][0] = ics::TnsFilter { length: long.len() as u8, order: 1, downward, coef_bits: 4, coefs: [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] };
        ch.tns = Some(tns);
        // TNS reaches band 42 at 44.1 kHz (table 4.155): lines below it.
        let top = usize::from(long[41]);
        let start = if downward { top - 1 } else { 0 };
        ch.coefficients[start] = 1.0;
        tools::tns(&bands, 4, &mut ch);
        for step in 0..top {
            let line = if downward { top - 1 - step } else { step };
            let want = (-k).powi(step as i32);
            assert!((ch.coefficients[line] - want).abs() < 1e-5, "downward {downward} step {step}");
        }
        assert!(ch.coefficients[top..].iter().all(|&v| v == 0.0), "nothing past TNS's top band");
    }
    // A short window's filter stays in its window: window 3, upward over
    // the 14 bands TNS reaches; the other windows untouched.
    let mut ch = blank_channel(EIGHT_SHORT, short.len() as u8);
    let mut tns = ics::Tns { coef_res: [1; 8], filters: Default::default(), counts: [0; 8] };
    tns.counts[3] = 1;
    tns.filters[3][0] = ics::TnsFilter { length: short.len() as u8, order: 1, downward: false, coef_bits: 4, coefs: [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] };
    ch.tns = Some(tns);
    ch.coefficients[3 * 128] = 1.0;
    ch.coefficients[2 * 128 + 5] = 7.0;
    tools::tns(&bands, 4, &mut ch);
    let top = usize::from(short[13]);
    for (i, &got) in ch.coefficients.iter().enumerate() {
        let want = if (384..384 + top).contains(&i) { (-k).powi(i as i32 - 384) } else if i == 261 { 7.0 } else { 0.0 };
        assert!((got - want).abs() < 1e-5, "short line {i}");
    }
}

fn blank_channel(window_sequence: u8, max_sfb: u8) -> Channel {
    let d = Decoder::new();
    let f = d.frame(&silence(4)).unwrap();
    let mut ch = the_channel(&f).clone();
    ch.info = info(window_sequence, SINE);
    ch.info.max_sfb = max_sfb;
    ch
}

#[test]
fn mid_side_turns_mid_and_side_into_left_and_right_and_back() {
    let (long, short) = tables::bands(4).unwrap();
    let bands = Bands { long, short };
    let mut rng = Rng(5);
    let mut left = blank_channel(ONLY_LONG, 20);
    let mut right = blank_channel(ONLY_LONG, 20);
    let l: Vec<f32> = (0..1024).map(|_| rng.below(2001) as f32 - 1000.0).collect();
    let r: Vec<f32> = (0..1024).map(|_| rng.below(2001) as f32 - 1000.0).collect();
    // An encoder's mid and side: (l + r) / 2 and (l - r) / 2.
    for i in 0..1024 {
        left.coefficients[i] = (l[i] + r[i]) / 2.0;
        right.coefficients[i] = (l[i] - r[i]) / 2.0;
    }
    let (mid, side) = (left.coefficients, right.coefficients);
    // Every other band, and band 4 coded as noise in the right channel.
    for c in [&mut left, &mut right] {
        c.codebooks[0][..20].fill(1);
    }
    right.codebooks[0][4] = NOISE_HCB;
    let ms = MidSide { mode: 1, used: [0b1010_1010_1010_1010_1010 | 1 << 4, 0, 0, 0, 0, 0, 0, 0] };
    tools::mid_side(&bands, &ms, &mut left, &mut right);
    let top = usize::from(long[19]);
    for sfb in 0..20 {
        let (start, end) = bands.range(&left.info, sfb);
        let on = ms.used(0, sfb) && sfb != 4;
        for i in start..end {
            if on {
                assert!((left.coefficients[i] - l[i]).abs() < 1e-3 && (right.coefficients[i] - r[i]).abs() < 1e-3, "band {sfb}");
            } else {
                assert_eq!((left.coefficients[i], right.coefficients[i]), (mid[i], side[i]), "band {sfb} left alone");
            }
        }
    }
    assert_eq!(&left.coefficients[top..], &mid[top..], "past max_sfb left alone");
    // Mode 0 changes nothing.
    let before = (left.coefficients, right.coefficients);
    tools::mid_side(&bands, &MidSide { mode: 0, used: [u64::MAX; 8] }, &mut left, &mut right);
    assert_eq!(before, (left.coefficients, right.coefficients));
}

#[test]
fn intensity_bands_copy_the_left_scaled_and_noise_bands_have_their_energy() {
    let (long, short) = tables::bands(4).unwrap();
    let bands = Bands { long, short };
    let mut left = blank_channel(ONLY_LONG, 10);
    let mut right = blank_channel(ONLY_LONG, 10);
    for (i, v) in left.coefficients.iter_mut().enumerate() {
        *v = i as f32 + 1.0;
    }
    right.codebooks[0][2] = ics::INTENSITY_HCB;
    right.scalefactors[0][2] = 8; // 2^(-8/4) = 1/4
    right.codebooks[0][3] = ics::INTENSITY_HCB2;
    right.scalefactors[0][3] = -4; // 2, out of phase
    let none = MidSide { mode: 0, used: [0; 8] };
    tools::intensity(&bands, &none, &left, &mut right);
    let (s2, e2) = bands.range(&right.info, 2);
    let (s3, e3) = bands.range(&right.info, 3);
    for i in s2..e2 {
        assert_eq!(right.coefficients[i], left.coefficients[i] / 4.0);
    }
    for i in s3..e3 {
        assert_eq!(right.coefficients[i], -2.0 * left.coefficients[i]);
    }
    // invert_intensity: mid/side per band, on, flips the phase.
    let flip = MidSide { mode: 1, used: [1 << 2, 0, 0, 0, 0, 0, 0, 0] };
    tools::intensity(&bands, &flip, &left, &mut right);
    for i in s2..e2 {
        assert_eq!(right.coefficients[i], -left.coefficients[i] / 4.0);
    }

    // Noise: band 5 at energy 40 has sum of squares 2^(40/2); the same
    // generator state gives the same band (deterministic); correlated in
    // the right channel where mid/side is on.
    let mut a = blank_channel(ONLY_LONG, 10);
    let mut b = blank_channel(ONLY_LONG, 10);
    for c in [&mut a, &mut b] {
        c.codebooks[0][5] = NOISE_HCB;
        c.codebooks[0][6] = NOISE_HCB;
    }
    a.scalefactors[0][5] = 40;
    b.scalefactors[0][5] = 44;
    a.scalefactors[0][6] = 40;
    b.scalefactors[0][6] = 40;
    let ms = MidSide { mode: 1, used: [1 << 5, 0, 0, 0, 0, 0, 0, 0] };
    let mut noise = tools::Noise(1);
    tools::noise(&bands, &mut a, Some((&mut b, &ms)), &mut noise);
    let (s5, e5) = bands.range(&a.info, 5);
    let (s6, e6) = bands.range(&a.info, 6);
    let energy = |c: &Channel, s: usize, e: usize| c.coefficients[s..e].iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>();
    assert!((energy(&a, s5, e5) / 2f64.powi(20) - 1.0).abs() < 1e-4);
    assert!((energy(&b, s5, e5) / 2f64.powi(22) - 1.0).abs() < 1e-4);
    for i in s5..e5 {
        assert!((b.coefficients[i] - 2.0 * a.coefficients[i]).abs() <= 1e-3 * a.coefficients[i].abs().max(1.0), "correlated: the same noise, 2x");
    }
    assert!((energy(&b, s6, e6) / 2f64.powi(20) - 1.0).abs() < 1e-4);
    assert!((s6..e6).any(|i| (b.coefficients[i] - a.coefficients[i]).abs() > 1.0), "uncorrelated: new noise");
    assert!(a.coefficients[..s5].iter().chain(&a.coefficients[e6..]).all(|&v| v == 0.0));
}

/// A frame whose spectrum is one line: `value` at `line` of a long
/// window at 44.1 kHz.
fn one_line(line: usize, value: i16, window_shape: u8) -> Vec<u8> {
    let (long, _) = tables::bands(4).unwrap();
    let band = long.iter().position(|&end| usize::from(end) > line).unwrap();
    let mut quantized = [0i16; 1024];
    quantized[line] = value;
    let plan = Plan {
        window_sequence: ONLY_LONG,
        grouping: 0,
        max_sfb: band as u8 + 1,
        global_gain: 100,
        sections: std::vec![if band > 0 { std::vec![(0, band), (11, 1)] } else { std::vec![(11, 1)] }],
        scalefactors: std::vec![std::vec![100; band + 1]],
        quantized,
    };
    let mut bytes = single(4, &plan);
    // The window shape bit: the byte after the header, ics_info's
    // fourth bit (after the 3-bit id, 4-bit tag, 8-bit gain, a reserved
    // bit and 2 of sequence) - bit 18 of the block.
    if window_shape == KBD {
        bytes[7 + 2] |= 0x80 >> 2;
    }
    bytes
}

/// The strongest of the DFT's bins, by magnitude, in `x`.
pub(super) fn dominant_bin(x: &[f64]) -> usize {
    let n = x.len();
    (1..n / 2)
        .max_by(|&a, &b| {
            let m = |k: usize| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, &v) in x.iter().enumerate() {
                    let t = 2.0 * PI * (k * i) as f64 / n as f64;
                    re += v * t.cos();
                    im -= v * t.sin();
                }
                re * re + im * im
            };
            m(a).partial_cmp(&m(b)).unwrap()
        })
        .unwrap()
}

/// A tone's frames as an encoder would make them: `amplitude` at
/// `cycles` per 4096 samples (so a 4096-sample DFT has it in one bin),
/// each 2048-sample frame windowed with the long sine window, its MDCT
/// quantized with every band in book 11 at scalefactor 140.
pub(super) fn tone_plans(cycles: usize, amplitude: f64, frames: usize) -> (Vec<f64>, Vec<Plan>) {
    let (long, _) = tables::bands(4).unwrap();
    let x: Vec<f64> = (0..1024 * (frames + 1)).map(|i| amplitude * (2.0 * PI * (cycles * i) as f64 / 4096.0).sin()).collect();
    let win = long_window(ONLY_LONG, SINE, SINE);
    let gain = 2f64.powf((140.0 - 100.0) / 4.0);
    let plans = (0..frames)
        .map(|f| {
            let z: Vec<f64> = x[1024 * f..1024 * f + 2048].iter().zip(&win).map(|(a, b)| a * b).collect();
            let mut quantized = [0i16; 1024];
            for (q, &c) in quantized.iter_mut().zip(&mdct(&z)) {
                let m = (f64::from(c).abs() / gain).powf(0.75).round();
                assert!(m <= 8191.0);
                *q = if c < 0.0 { -(m as i16) } else { m as i16 };
            }
            let n = long.len();
            Plan { window_sequence: ONLY_LONG, grouping: 0, max_sfb: n as u8, global_gain: 140, sections: std::vec![std::vec![(11, n)]], scalefactors: std::vec![std::vec![140; n]], quantized }
        })
        .collect();
    (x, plans)
}

/// Decoded against the input it was coded from, the signal-to-noise
/// ratio in dB. (Frame f >= 1 plays input [1024 f, 1024 f + 1024): the
/// overlap of its window's first half with the previous one's second.)
fn snr(decoded: &[f64], input: &[f64]) -> f64 {
    let signal: f64 = input.iter().map(|v| v * v).sum();
    let noise: f64 = decoded.iter().zip(input).map(|(a, b)| (a - b) * (a - b)).sum();
    10.0 * (signal / noise.max(1e-9)).log10()
}

#[test]
fn a_coded_tone_plays_back_at_its_frequency() {
    for cycles in [81usize, 203, 600] {
        let (x, plans) = tone_plans(cycles, 12000.0, 7);
        let mut stream = Stream::new();
        let mut out = Vec::new();
        for p in &plans {
            let bytes = single(4, p);
            assert_eq!(stream.decode(&bytes, &mut out).unwrap(), bytes.len());
        }
        assert_eq!((stream.rate(), stream.channels(), out.len()), (44100, 1, 7 * 1024));
        let got: Vec<f64> = out[1024..1024 + 4096].iter().map(|&v| f64::from(v)).collect();
        assert_eq!(dominant_bin(&got), cycles, "{cycles} cycles");
        let s = snr(&got, &x[1024..1024 + 4096]);
        assert!(s > 40.0, "{cycles} cycles: {s:.1} dB");
    }
}

#[test]
fn silent_frames_decode_to_silence_and_loud_ones_clip() {
    let mut stream = Stream::new();
    let mut out = Vec::new();
    for rate in [3u32, 4, 8] {
        let bytes = silence(rate);
        stream.decode(&bytes, &mut out).unwrap();
        assert_eq!(stream.rate(), tables::RATES[rate as usize]);
    }
    assert_eq!(out.len(), 3 * 1024);
    assert!(out.iter().all(|&v| v == 0));
    assert_eq!((crate::to_i16(1e9), crate::to_i16(-1e9), crate::to_i16(f32::NAN)), (32767, -32768, 0));
    assert_eq!((crate::to_i16(1.49), crate::to_i16(-1.5), crate::to_i16(2.5)), (1, -2, 3));
}

#[test]
fn a_pair_decodes_to_two_interleaved_channels_with_or_without_mid_side() {
    // Left a tone of 81 cycles, right 181; sent as left/right, then as
    // mid/side on every band (mid = (l + r) / 2, side = (l - r) / 2,
    // coded as their own spectra), each channel back in its own slot.
    let (xl, left) = tone_plans(81, 9000.0, 6);
    let (xr, right) = tone_plans(181, 9000.0, 6);
    for mode in [0u32, 2] {
        let mut stream = Stream::new();
        let mut out = Vec::new();
        for (l, r) in left.iter().zip(&right) {
            let (a, b) = if mode == 0 {
                (l.quantized, r.quantized)
            } else {
                // The spectra are linear in the signal: quantize the sum
                // and difference of the dequantized lines again.
                let back = |q: i16| f64::from(q).abs().powf(4.0 / 3.0) * f64::from(q).signum();
                let again = |v: f64| (v.abs().powf(0.75).round() * v.signum()) as i16;
                let mut m = [0i16; 1024];
                let mut s = [0i16; 1024];
                for i in 0..1024 {
                    m[i] = again((back(l.quantized[i]) + back(r.quantized[i])) / 2.0);
                    s[i] = again((back(l.quantized[i]) - back(r.quantized[i])) / 2.0);
                }
                (m, s)
            };
            let pa = Plan { quantized: a, sections: l.sections.clone(), scalefactors: l.scalefactors.clone(), ..*l };
            let pb = Plan { quantized: b, sections: l.sections.clone(), scalefactors: l.scalefactors.clone(), ..*l };
            let bytes = frame(4, 2, |w| {
                w.put(1, 3); // ID_CPE
                w.put(0, 4);
                w.put(1, 1); // common window
                put_info(w, &pa);
                w.put(mode, 2);
                put_channel(w, &pa, 4, false);
                put_channel(w, &pb, 4, false);
            });
            stream.decode(&bytes, &mut out).unwrap();
        }
        assert_eq!((stream.channels(), out.len()), (2, 6 * 2048));
        let ch = |c: usize| -> Vec<f64> { out.chunks(2).skip(1024).take(4096).map(|p| f64::from(p[c])).collect() };
        assert_eq!((dominant_bin(&ch(0)), dominant_bin(&ch(1))), (81, 181), "mode {mode}");
        assert!(snr(&ch(0), &xl[1024..1024 + 4096]) > 35.0 && snr(&ch(1), &xr[1024..1024 + 4096]) > 35.0, "mode {mode}");
    }
}

#[test]
fn the_stream_decoder_refuses_or_plays_cut_changed_and_made_up_frames() {
    let mut frames = rich();
    frames.push(one_line(101, 900, KBD));
    for f in &frames {
        let mut stream = Stream::new();
        let mut out = Vec::new();
        stream.decode(f, &mut out).unwrap();
        for n in 0..f.len() {
            let mut o = Vec::new();
            assert!(stream.decode(&f[..n], &mut o).is_err() || n == f.len());
            assert!(o.is_empty(), "nothing out of a refused frame");
        }
        for i in 0..f.len() {
            for change in [0xFFu8, 0x01, 0x80, 0x10, 0x40] {
                let mut g = f.clone();
                g[i] ^= change;
                let _ = stream.decode(&g, &mut out);
            }
        }
    }
    let mut rng = Rng(777);
    let mut stream = Stream::new();
    let mut out = Vec::new();
    for i in 0..3000 {
        let len = 7 + rng.below(700) as usize;
        let mut f: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if i % 4 != 0 {
            let h = adts_header(len, rng.below(12) as u32, 1 + rng.below(7) as u32);
            f[..7].copy_from_slice(&h);
        }
        out.clear();
        if let Ok(n) = stream.decode(&f, &mut out) {
            assert_eq!(n, len);
            assert_eq!(out.len() % (1024 * stream.channels()), 0);
        }
        let c = config::Config { object_type: 2, rate_index: rng.below(12) as u8, channels_config: 1 + rng.below(7) as u8 };
        let _ = stream.decode_raw(&c, &f[7..], &mut out);
    }
}

/// `aac/testdata/tone441.aac`: 22 frames (22528 samples, 511 ms) of a
/// 441.4 Hz tone (41 cycles in 4096 samples) at 44.1 kHz, mono, made by
/// the tests' encoder - the file for `play` in a boot's audio test,
/// since this machine has no AAC encoder. Written if missing; else it
/// must be what the encoder makes now, and must decode to its tone.
#[test]
fn the_testdata_tone_is_the_encoders_and_plays_its_tone() {
    let (x, plans) = tone_plans(41, 8000.0, 22);
    let made: Vec<u8> = plans.iter().flat_map(|p| single(4, p)).collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/tone441.aac");
    match std::fs::read(path) {
        Ok(kept) => assert!(kept == made, "{path} is not what the encoder makes (delete it to write it again)"),
        Err(_) => std::fs::write(path, &made).unwrap(),
    }
    let mut stream = Stream::new();
    let mut out = Vec::new();
    let mut at = 0;
    while at < made.len() {
        at += stream.decode(&made[at..], &mut out).unwrap();
    }
    assert_eq!(out.len(), 22528);
    let got: Vec<f64> = out[1024..1024 + 4096].iter().map(|&v| f64::from(v)).collect();
    assert_eq!(dominant_bin(&got), 41);
    assert!(snr(&got, &x[1024..1024 + 4096]) > 40.0);
}
